//! The hold: real Core, made-up notices put on its bus, its clock moved and never waited for
//! (docs/api.md, "Calendar and held notifications").

mod common;
use chrono::{DateTime, TimeDelta, Utc};
use common::direct::{id_of, rig, Rig};
use serde_json::{json, Value};
use std::os::unix::fs::PermissionsExt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use switchyard_core::bus::{EventBus, Line};
use switchyard_core::engine::{Engine, MeetingHold};
use switchyard_proto::{Event, Hold, HoldReason, NoticeKind, SessionState};
use tokio::sync::{mpsc, watch};

const MINUTE: i64 = 60;
const HOUR: i64 = 3600;
const GENERIC: &str = "While notifications were held";

#[derive(Clone)]
struct Sink(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Sink {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

struct Ears(mpsc::Receiver<Line>);

fn subscribe(bus: &EventBus) -> Ears {
    static NEXT: AtomicU64 = AtomicU64::new(1 << 40);
    let (tx, rx) = mpsc::channel(100_000);
    let kill = Arc::new(watch::channel(false).0);
    bus.subscribe(NEXT.fetch_add(1, Ordering::SeqCst), tx, kill);
    Ears(rx)
}

fn params(line: Line) -> Value {
    serde_json::from_str::<Value>(&line).unwrap()["params"].clone()
}

impl Ears {
    /// Every event that is there now.
    fn all(&mut self) -> Vec<Value> {
        std::iter::from_fn(|| self.0.try_recv().ok().map(params)).collect()
    }

    fn notices(&mut self) -> Vec<Value> {
        let all = self.all().into_iter();
        all.filter(|e| e["type"] == "notice")
            .map(|e| e["data"].clone())
            .collect()
    }

    /// The next summary; Core's own loop may be the one that sends it.
    async fn summary(&mut self) -> (String, String) {
        loop {
            let line = tokio::time::timeout(Duration::from_secs(20), self.0.recv())
                .await
                .expect("no summary")
                .unwrap();
            let e = params(line);
            if e["type"] == "notice" {
                assert_eq!(e["data"]["kind"], "hold_summary", "{e}");
                assert!(e["data"]["session_id"].is_null());
                return (text(&e["data"]["title"]), text(&e["data"]["body"]));
            }
        }
    }

    /// Nothing more comes, also after another tick.
    async fn silent(&mut self, engine: &Engine) {
        engine.hold_tick();
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(self.notices(), Vec::<Value>::new());
    }
}

fn text(v: &Value) -> String {
    v.as_str().unwrap().to_string()
}

fn engine(rig: &Rig) -> Arc<Engine> {
    rig.core.as_ref().unwrap().engine.clone()
}

fn listen(rig: &Rig) -> Ears {
    subscribe(&rig.core.as_ref().unwrap().bus)
}

fn later(rig: &Rig, seconds: i64) {
    rig.cfg.clock_ahead.fetch_add(seconds, Ordering::SeqCst);
}

fn now(rig: &Rig) -> DateTime<Utc> {
    Utc::now() + TimeDelta::seconds(rig.cfg.clock_ahead.load(Ordering::SeqCst))
}

fn say(rig: &Rig, kind: NoticeKind, session: Option<&str>, title: &str) {
    rig.core.as_ref().unwrap().bus.publish(&Event::Notice {
        kind,
        title: title.into(),
        body: "a-body-that-stays-out".into(),
        session_id: session.map(str::to_string),
        connector: None,
        question_id: None,
    });
}

fn update(rig: &Rig, title: &str) {
    say(rig, NoticeKind::UpdateAvailable, None, title);
}

fn meeting(rig: &Rig, title: &str, from: i64, to: i64) -> MeetingHold {
    MeetingHold {
        title: title.into(),
        starts: now(rig) + TimeDelta::seconds(from),
        until: now(rig) + TimeDelta::seconds(to),
    }
}

/// Stored sessions in these states, copies of one real one.
async fn sessions(rig: &mut Rig, states: &[(&str, SessionState)]) {
    let id = id_of(&rig.scratch(json!({})).await);
    let store = rig.store();
    let one = store.get_session(&id).unwrap().unwrap();
    for (name, state) in states {
        let mut s = one.clone();
        s.id = name.to_string();
        s.name = name.to_string();
        s.state = *state;
        store.upsert_session(&s).unwrap();
    }
}

fn file(rig: &Rig) -> std::path::PathBuf {
    rig.cfg.data_dir.join("held_notices.json")
}

/// The file holds no body of a notice, no title of a meeting, and is the owner's alone.
fn check_file(rig: &Rig) -> Value {
    let text = std::fs::read_to_string(file(rig)).unwrap();
    for word in ["a-body-that-stays-out", "Sprint", "Design talk"] {
        assert!(!text.contains(word), "{word} in {text}");
    }
    let mode = std::fs::metadata(file(rig)).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
    serde_json::from_str(&text).unwrap()
}

fn with_account(rig: &Rig) {
    let file = json!({"client_id": "x.apps.googleusercontent.com",
        "accounts": [{"account": "dana@example.com", "since": "2026-12-01T00:00:00Z"}]});
    std::fs::write(rig.cfg.data_dir.join("calendar.json"), file.to_string()).unwrap();
}

/// Stops Core once it serves: a stop before the server's task first ran is not seen by it.
async fn stop(rig: &mut Rig) {
    rig.ok("system.ping", json!({})).await;
    rig.stop_core().await;
}

async fn restart(rig: &mut Rig) -> Ears {
    stop(rig).await;
    rig.start_core().await;
    listen(rig)
}

#[tokio::test(flavor = "multi_thread")]
async fn without_a_hold_every_notice_goes_out_as_today() {
    let rig = rig().await;
    let mut ears = listen(&rig);
    // Nothing was ever held: nothing is written.
    assert!(!file(&rig).exists());
    say(&rig, NoticeKind::AgentFailed, Some("a"), "api-retry");
    update(&rig, "Update available");
    assert_eq!(ears.notices().len(), 2);
    assert_eq!(engine(&rig).hold_get(), Hold::default());
    ears.silent(&engine(&rig)).await;
    assert!(!file(&rig).exists());
}

#[tokio::test]
async fn a_bus_without_a_gate_is_as_today() {
    let bus = EventBus::new();
    let mut ears = subscribe(&bus);
    bus.publish(&Event::Notice {
        kind: NoticeKind::AgentFailed,
        title: "t".into(),
        body: "b".into(),
        session_id: None,
        connector: None,
        question_id: None,
    });
    assert_eq!(ears.notices().len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_hold_by_hand_keeps_notices_and_lets_other_events_pass() {
    let mut rig = rig().await;
    let mut ears = listen(&rig);
    let held = rig.ok("hold.start", json!({"minutes": 60})).await;
    assert_eq!(held["on"], true);
    assert_eq!(held["reason"], "manual");
    let bus = &rig.core.as_ref().unwrap().bus;
    bus.publish(&Event::InboxChanged { unseen: 1 });
    bus.publish(&Event::CalendarChanged {});
    say(&rig, NoticeKind::WaitingOnYou, Some("a"), "api-retry");
    let seen = ears.all();
    let types: Vec<_> = seen.iter().map(|e| e["type"].as_str().unwrap()).collect();
    assert!(types.contains(&"inbox_changed"), "{types:?}");
    assert!(types.contains(&"calendar_changed"), "{types:?}");
    assert!(types.contains(&"hold_changed"), "{types:?}");
    assert!(!types.contains(&"notice"), "{types:?}");
    assert_eq!(rig.ok("hold.get", json!({})).await["held"], 1);
    check_file(&rig);
}

#[tokio::test(flavor = "multi_thread")]
async fn its_end_sends_one_summary_with_the_right_counts() {
    let mut rig = rig().await;
    use SessionState::{Done, Failed, Running, WaitingOnMe};
    let states = [
        ("a", WaitingOnMe),
        ("b", WaitingOnMe),
        ("c", Running),
        ("d", Done),
        ("e", Failed),
    ];
    sessions(&mut rig, &states).await;
    let mut ears = listen(&rig);
    engine(&rig).hold_start(60).unwrap();
    for id in ["a", "b", "c"] {
        say(&rig, NoticeKind::WaitingOnYou, Some(id), id);
    }
    say(&rig, NoticeKind::AgentFinished, Some("d"), "d");
    say(&rig, NoticeKind::AgentFailed, Some("e"), "e");
    say(
        &rig,
        NoticeKind::ConnectorRefused,
        None,
        "GitHub is not connected any more",
    );
    update(&rig, "Update available");
    update(&rig, "Update available");
    later(&rig, 61 * MINUTE);
    engine(&rig).hold_tick();
    let (title, body) = ears.summary().await;
    assert_eq!(title, GENERIC);
    assert_eq!(
        body,
        "2 agents wait for you, 1 finished, 1 failed. Also: GitHub is not connected any more; \
         Update available."
    );
    assert_eq!(engine(&rig).hold_get(), Hold::default());
    ears.silent(&engine(&rig)).await;
    check_file(&rig);
}

#[tokio::test(flavor = "multi_thread")]
async fn show_them_now_ends_it_and_the_same_meeting_does_not_hold_again() {
    let rig = rig().await;
    let mut ears = listen(&rig);
    let e = engine(&rig);
    let first = meeting(&rig, "Sprint review", -MINUTE, 30 * MINUTE);
    e.hold_set_meeting(Some(first.clone()));
    assert_eq!(e.hold_get().reason, Some(HoldReason::Meeting));
    assert_eq!(e.hold_get().until, Some(first.until));
    update(&rig, "one");
    e.hold_release().unwrap();
    assert_eq!(ears.summary().await.0, "While you were in Sprint review");
    later(&rig, 5);
    e.hold_set_meeting(Some(first));
    assert!(!e.hold_get().on);
    update(&rig, "two");
    assert_eq!(ears.notices().len(), 1);
    later(&rig, 5);
    e.hold_set_meeting(Some(meeting(&rig, "Design talk", -1, 30 * MINUTE)));
    assert!(e.hold_get().on);
    update(&rig, "three");
    assert_eq!(ears.notices(), Vec::<Value>::new());
    check_file(&rig);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_meeting_and_a_hold_by_hand_end_with_the_later() {
    let rig = rig().await;
    let mut ears = listen(&rig);
    let e = engine(&rig);
    e.hold_start(60).unwrap();
    let by_hand = e.hold_get().until.unwrap();
    e.hold_set_meeting(Some(meeting(&rig, "Sprint review", -MINUTE, 30 * MINUTE)));
    assert_eq!(e.hold_get().reason, Some(HoldReason::Meeting));
    assert_eq!(e.hold_get().until, Some(by_hand));
    update(&rig, "one");
    later(&rig, 31 * MINUTE);
    e.hold_set_meeting(None);
    assert_eq!(e.hold_get().reason, Some(HoldReason::Manual));
    ears.silent(&e).await;
    later(&rig, 30 * MINUTE);
    e.hold_tick();
    assert_eq!(ears.summary().await.0, "While notifications were held");
    assert!(!e.hold_get().on);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_hold_by_hand_that_outlasted_its_meeting_names_none_also_when_both_are_over() {
    let rig = rig().await;
    let mut ears = listen(&rig);
    let e = engine(&rig);
    e.hold_start(60).unwrap();
    e.hold_set_meeting(Some(meeting(&rig, "Sprint review", -MINUTE, 30 * MINUTE)));
    update(&rig, "one");
    // Nothing looks between the end of the meeting and the end of the hold by hand.
    later(&rig, 61 * MINUTE);
    e.hold_tick();
    assert_eq!(ears.summary().await.0, "While notifications were held");
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_held_is_no_summary() {
    let rig = rig().await;
    let mut ears = listen(&rig);
    let e = engine(&rig);
    e.hold_start(10).unwrap();
    later(&rig, 11 * MINUTE);
    ears.silent(&e).await;
    e.hold_set_meeting(Some(meeting(&rig, "Sprint review", -1, MINUTE)));
    e.hold_set_meeting(None);
    ears.silent(&e).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn after_four_hours_a_summary_comes_and_the_hold_begins_anew() {
    let rig = rig().await;
    let mut ears = listen(&rig);
    let e = engine(&rig);
    let starts = now(&rig) - TimeDelta::seconds(1);
    let chain = |rig: &Rig| MeetingHold {
        title: "Sprint review".into(),
        starts,
        until: now(rig) + TimeDelta::seconds(4 * HOUR),
    };
    e.hold_set_meeting(Some(chain(&rig)));
    for n in 0..6 {
        update(&rig, &format!("notice {n}"));
        later(&rig, 4 * HOUR);
        e.hold_set_meeting(Some(chain(&rig)));
        assert_eq!(
            ears.summary().await,
            (
                "While you were in Sprint review".to_string(),
                format!("Also: notice {n}.")
            )
        );
        let held = e.hold_get();
        assert!(held.on && held.held == 0, "{held:?}");
        assert!(held.until.unwrap() <= now(&rig) + TimeDelta::seconds(4 * HOUR));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_restart_in_a_hold_by_hand_keeps_what_was_held() {
    let mut rig = rig().await;
    engine(&rig).hold_start(60).unwrap();
    update(&rig, "one");
    let mut ears = restart(&mut rig).await;
    let e = engine(&rig);
    assert_eq!(e.hold_get().held, 1);
    assert_eq!(e.hold_get().reason, Some(HoldReason::Manual));
    update(&rig, "two");
    ears.silent(&e).await;
    later(&rig, 61 * MINUTE);
    e.hold_tick();
    assert_eq!(ears.summary().await.1, "Also: one; two.");
    ears.silent(&e).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_meeting_title_in_a_held_notice_stays_in_memory() {
    let log = Arc::new(Mutex::new(Vec::new()));
    let sink = Sink(log.clone());
    // For the whole process: one set for this thread alone misses what the other tests, which
    // run beside it without one, have made tracing ignore.
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_writer(move || sink.clone())
        .finish();
    tracing::subscriber::set_global_default(subscriber).unwrap();
    let mut rig = rig().await;
    engine(&rig).hold_start(60).unwrap();
    say(
        &rig,
        NoticeKind::MeetingSoon,
        None,
        "Sprint review in 10 minutes",
    );
    update(&rig, "one");
    assert_eq!(check_file(&rig)["kept"].as_array().unwrap().len(), 2);
    let mut ears = restart(&mut rig).await;
    let e = engine(&rig);
    assert_eq!(e.hold_get().held, 2);
    e.hold_release().unwrap();
    assert_eq!(ears.summary().await.1, "Also: one; and 1 more.");
    ears.silent(&e).await;
    // Also not by the warning about a notice that cannot be held.
    e.hold_start(60).unwrap();
    std::fs::create_dir(rig.cfg.data_dir.join("held_notices.json.new")).unwrap();
    say(
        &rig,
        NoticeKind::MeetingSoon,
        None,
        "Sprint review in 9 minutes",
    );
    say(
        &rig,
        NoticeKind::MeetingSoon,
        None,
        "Sprint review in 8 minutes",
    );
    let shown = format!("{:?}", meeting(&rig, "Sprint review", -1, HOUR));
    assert!(!shown.contains("Sprint"), "{shown}");
    let log = String::from_utf8(log.lock().unwrap().clone()).unwrap();
    // Said once, however often it fails.
    let ours = format!("{} is not written", file(&rig).display());
    assert_eq!(log.matches(&ours).count(), 1, "{log}");
    assert!(!log.contains("Sprint"), "{log}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_restart_in_a_meeting_waits_for_the_calendar_and_goes_on() {
    let mut rig = rig().await;
    let chain = meeting(&rig, "Sprint review", -MINUTE, 30 * MINUTE);
    engine(&rig).hold_set_meeting(Some(chain.clone()));
    update(&rig, "one");
    with_account(&rig);
    let mut ears = restart(&mut rig).await;
    let e = engine(&rig);
    update(&rig, "two");
    ears.silent(&e).await;
    assert_eq!(e.hold_get().held, 2);
    check_file(&rig);
    e.hold_set_meeting(Some(chain));
    ears.silent(&e).await;
    assert_eq!(e.hold_get().held, 2);
    e.hold_set_meeting(None);
    assert_eq!(ears.summary().await.1, "Also: one; two.");
    ears.silent(&e).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_calendar_that_does_not_answer_is_waited_for_a_minute() {
    let mut rig = rig().await;
    engine(&rig).hold_set_meeting(Some(meeting(&rig, "Sprint review", -1, HOUR)));
    update(&rig, "one");
    with_account(&rig);
    let mut ears = restart(&mut rig).await;
    let e = engine(&rig);
    later(&rig, 50);
    ears.silent(&e).await;
    later(&rig, 11);
    e.hold_tick();
    assert_eq!(ears.summary().await, (GENERIC.into(), "Also: one.".into()));
    assert!(!e.hold_get().on);
    ears.silent(&e).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn without_an_account_the_summary_comes_at_once() {
    let mut rig = rig().await;
    engine(&rig).hold_set_meeting(Some(meeting(&rig, "Sprint review", -1, HOUR)));
    update(&rig, "one");
    let mut ears = restart(&mut rig).await;
    let e = engine(&rig);
    e.hold_tick();
    assert_eq!(ears.summary().await.1, "Also: one.");
    ears.silent(&e).await;
    let mut again = restart(&mut rig).await;
    again.silent(&engine(&rig)).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_summary_nobody_heard_waits_also_over_a_restart() {
    let mut rig = rig().await;
    let e = engine(&rig);
    e.hold_start(10).unwrap();
    update(&rig, "one");
    e.hold_release().unwrap();
    assert!(!e.hold_get().on);
    assert_eq!(e.hold_get().held, 0);
    drop(e);
    let mut ears = restart(&mut rig).await;
    let e = engine(&rig);
    e.hold_tick();
    assert_eq!(ears.summary().await.1, "Also: one.");
    ears.silent(&e).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn show_them_now_is_remembered_over_a_restart() {
    let mut rig = rig().await;
    let chain = meeting(&rig, "Sprint review", -MINUTE, 30 * MINUTE);
    engine(&rig).hold_set_meeting(Some(chain.clone()));
    engine(&rig).hold_release().unwrap();
    restart(&mut rig).await;
    let e = engine(&rig);
    e.hold_set_meeting(Some(chain));
    assert!(!e.hold_get().on);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_restart_does_not_give_a_hold_four_more_hours() {
    let mut rig = rig().await;
    let chain = meeting(&rig, "Sprint review", -MINUTE, 8 * HOUR);
    engine(&rig).hold_set_meeting(Some(chain.clone()));
    update(&rig, "one");
    later(&rig, 3 * HOUR);
    with_account(&rig);
    let mut ears = restart(&mut rig).await;
    let e = engine(&rig);
    e.hold_set_meeting(Some(chain.clone()));
    ears.silent(&e).await;
    later(&rig, HOUR);
    e.hold_tick();
    assert_eq!(ears.summary().await.1, "Also: one.");
    assert!(e.hold_get().on);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_file_has_no_body_and_no_meeting() {
    let rig = rig().await;
    let e = engine(&rig);
    e.hold_set_meeting(Some(meeting(&rig, "Sprint review", -1, HOUR)));
    say(
        &rig,
        NoticeKind::MeetingSoon,
        None,
        "Design talk in 10 minutes",
    );
    let kept = check_file(&rig);
    assert_eq!(kept["kept"].as_array().unwrap().len(), 1);
    let mut ears = listen(&rig);
    e.hold_release().unwrap();
    assert_eq!(ears.summary().await.1, "Also: Design talk in 10 minutes.");
    assert_eq!(check_file(&rig)["kept"], json!([]));
}

#[tokio::test(flavor = "multi_thread")]
async fn more_than_200_are_counted_not_kept() {
    let rig = rig().await;
    let mut ears = listen(&rig);
    let e = engine(&rig);
    e.hold_start(60).unwrap();
    for n in 0..250 {
        update(&rig, &format!("n{n}"));
    }
    assert_eq!(e.hold_get().held, 250);
    let kept = check_file(&rig);
    assert_eq!(kept["kept"].as_array().unwrap().len(), 200);
    assert_eq!(kept["more"]["update_available"], 50);
    e.hold_release().unwrap();
    assert_eq!(
        ears.summary().await.1,
        "Also: n0; n1; n2; n3; n4; and 245 more."
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_summary_is_at_most_500_characters() {
    let rig = rig().await;
    let mut ears = listen(&rig);
    let e = engine(&rig);
    e.hold_start(60).unwrap();
    for n in 0..5 {
        update(&rig, &format!("{n}{}", "x".repeat(300)));
    }
    e.hold_release().unwrap();
    let body = ears.summary().await.1;
    assert!(body.chars().count() <= 500, "{body}");
    assert!(body.ends_with("and 4 more."), "{body}");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_summary_itself_is_never_held() {
    let rig = rig().await;
    let mut ears = listen(&rig);
    let e = engine(&rig);
    e.hold_set_meeting(Some(meeting(&rig, "Sprint review", -1, 9 * HOUR)));
    update(&rig, "one");
    later(&rig, 4 * HOUR);
    e.hold_tick();
    assert_eq!(ears.summary().await.1, "Also: one.");
    assert!(e.hold_get().on);
    assert_eq!(e.hold_get().held, 0);
}

/// The next `hold_changed`; Core's own loop may be the one that sends it.
async fn changed(ears: &mut Ears) {
    loop {
        let line = tokio::time::timeout(Duration::from_secs(20), ears.0.recv())
            .await
            .expect("no hold_changed")
            .unwrap();
        if params(line)["type"] == "hold_changed" {
            return;
        }
    }
}

async fn no_change(ears: &mut Ears) {
    tokio::time::sleep(Duration::from_millis(400)).await;
    let changes: Vec<_> = ears.all();
    assert!(
        changes.iter().all(|e| e["type"] != "hold_changed"),
        "{changes:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_growing_count_is_told_at_most_every_two_seconds() {
    let rig = rig().await;
    let e = engine(&rig);
    e.hold_start(60).unwrap();
    later(&rig, 3);
    let mut ears = listen(&rig);
    update(&rig, "n0");
    e.hold_tick();
    changed(&mut ears).await;
    for n in 1..20 {
        update(&rig, &format!("n{n}"));
    }
    e.hold_tick();
    no_change(&mut ears).await;
    later(&rig, 2);
    e.hold_tick();
    changed(&mut ears).await;
    assert_eq!(e.hold_get().held, 20);
    no_change(&mut ears).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_that_finished_and_waits_counts_once() {
    let mut rig = rig().await;
    sessions(&mut rig, &[("a", SessionState::WaitingOnMe)]).await;
    let mut ears = listen(&rig);
    let e = engine(&rig);
    e.hold_start(60).unwrap();
    say(&rig, NoticeKind::WaitingOnYou, Some("a"), "a");
    say(&rig, NoticeKind::AgentFinished, Some("a"), "a");
    e.hold_release().unwrap();
    assert_eq!(ears.summary().await.1, "1 agent waits for you.");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_meeting_that_is_prolonged_as_it_ends_goes_on() {
    let rig = rig().await;
    let mut ears = listen(&rig);
    let e = engine(&rig);
    let first = meeting(&rig, "Sprint review", -MINUTE, MINUTE);
    e.hold_set_meeting(Some(first.clone()));
    update(&rig, "one");
    later(&rig, 61);
    // The same chain with a later end, told after the end it had.
    e.hold_set_meeting(Some(MeetingHold {
        until: now(&rig) + TimeDelta::seconds(30 * MINUTE),
        ..first
    }));
    ears.silent(&e).await;
    assert_eq!(e.hold_get().held, 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_hold_that_had_its_four_hours_waits_for_no_calendar() {
    let mut rig = rig().await;
    engine(&rig).hold_set_meeting(Some(meeting(&rig, "Sprint review", -1, 9 * HOUR)));
    update(&rig, "one");
    // The time passes while Core is down.
    stop(&mut rig).await;
    later(&rig, 4 * HOUR + 1);
    with_account(&rig);
    rig.start_core().await;
    let mut ears = listen(&rig);
    let e = engine(&rig);
    e.hold_tick();
    assert_eq!(ears.summary().await.1, "Also: one.");
    assert!(!e.hold_get().on);
    e.hold_start(10).unwrap();
    later(&rig, 61);
    e.hold_tick();
    assert!(e.hold_get().on);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_release_from_a_later_clock_counts_as_now() {
    let mut rig = rig().await;
    later(&rig, 2 * HOUR);
    engine(&rig).hold_release().unwrap();
    stop(&mut rig).await;
    later(&rig, -2 * HOUR);
    rig.start_core().await;
    let e = engine(&rig);
    later(&rig, 5);
    e.hold_set_meeting(Some(meeting(&rig, "Sprint review", -1, HOUR)));
    assert!(e.hold_get().on);
}

#[tokio::test(flavor = "multi_thread")]
async fn hold_start_takes_one_to_240_minutes() {
    let mut rig = rig().await;
    for minutes in [0, 241] {
        let (code, _) = rig.err("hold.start", json!({ "minutes": minutes })).await;
        assert_eq!(code, -32602);
        assert!(engine(&rig).hold_start(minutes).is_err());
    }
    for minutes in [1, 240] {
        let held = rig.ok("hold.start", json!({ "minutes": minutes })).await;
        assert_eq!(held["on"], true);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_second_start_sets_a_new_end() {
    let rig = rig().await;
    let e = engine(&rig);
    e.hold_start(60).unwrap();
    e.hold_start(5).unwrap();
    assert!(e.hold_get().until.unwrap() <= now(&rig) + TimeDelta::seconds(5 * MINUTE));
    later(&rig, 6 * MINUTE);
    e.hold_tick();
    assert!(!e.hold_get().on);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_clock_set_back_ends_the_hold_with_its_summary() {
    let rig = rig().await;
    let mut ears = listen(&rig);
    let e = engine(&rig);
    e.hold_start(60).unwrap();
    update(&rig, "one");
    later(&rig, -2 * HOUR);
    e.hold_tick();
    assert_eq!(ears.summary().await.1, "Also: one.");
    assert!(!e.hold_get().on);
    update(&rig, "two");
    assert_eq!(ears.notices().len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_notice_that_cannot_be_written_down_is_sent() {
    let rig = rig().await;
    let mut ears = listen(&rig);
    let e = engine(&rig);
    e.hold_start(60).unwrap();
    // Nothing can be written where the new file would be.
    std::fs::create_dir(rig.cfg.data_dir.join("held_notices.json.new")).unwrap();
    update(&rig, "one");
    assert_eq!(ears.notices().len(), 1);
    assert_eq!(e.hold_get().held, 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_that_cannot_be_read_is_said() {
    let mut rig = rig().await;
    stop(&mut rig).await;
    std::fs::write(file(&rig), "not json").unwrap();
    rig.start_core().await;
    let mut ears = listen(&rig);
    engine(&rig).hold_tick();
    assert_eq!(
        ears.summary().await,
        (
            GENERIC.into(),
            "Some held notifications could not be read.".into()
        )
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_is_lost_when_notices_come_while_holds_end() {
    const EACH: usize = 100;
    let rig = rig().await;
    let mut ears = listen(&rig);
    let e = engine(&rig);
    let bus = rig.core.as_ref().unwrap().bus.clone();
    e.hold_start(60).unwrap();
    let publishers: Vec<_> = (0..4)
        .map(|t| {
            let bus = bus.clone();
            std::thread::spawn(move || {
                for n in 0..EACH {
                    bus.publish(&Event::Notice {
                        kind: NoticeKind::UpdateAvailable,
                        title: format!("t{t}-{n}"),
                        body: String::new(),
                        session_id: None,
                        connector: None,
                        question_id: None,
                    });
                }
            })
        })
        .collect();
    while publishers.iter().any(|p| !p.is_finished()) {
        e.hold_release().unwrap();
        e.hold_start(60).unwrap();
    }
    for p in publishers {
        p.join().unwrap();
    }
    e.hold_release().unwrap();
    let mut told = 0;
    // Core's own loop may still be sending a summary.
    while told < 4 * EACH {
        let line = tokio::time::timeout(Duration::from_secs(20), ears.0.recv())
            .await
            .unwrap_or_else(|_| panic!("only {told} were told"))
            .unwrap();
        let event = params(line);
        if event["type"] != "notice" {
            continue;
        }
        let notice = &event["data"];
        if notice["kind"] != "hold_summary" {
            told += 1;
            continue;
        }
        let body = notice["body"].as_str().unwrap();
        let list = body.strip_prefix("Also: ").unwrap().trim_end_matches('.');
        for part in list.split("; ") {
            told += match part.strip_suffix(" more") {
                Some(n) => n.trim_start_matches("and ").parse().unwrap(),
                None => 1,
            };
        }
    }
    assert_eq!(told, 4 * EACH);
}
