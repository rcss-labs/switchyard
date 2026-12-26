//! The loop that asks Google, the row and the word before: real Core against stand-ins of
//! Google and the key store, its clock moved and never waited for.

mod common;
#[path = "common/google.rs"]
mod google;
#[path = "common/google_calendar.rs"]
mod google_calendar;

use chrono::{DateTime, Local, TimeDelta, Utc};
use common::direct::{id_of, Rig};
use google::{rig_with, Stand, CLIENT, CLIENT_SECRET};
use google_calendar::{event, Failure, GoogleCalendar, BLOCKED_SENTENCE};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use switchyard_core::bus::Line;
use switchyard_core::engine::Engine;
use switchyard_proto::{Event, Hold, HoldReason, NoticeKind, SessionState};
use switchyard_secrets::Secret;
use tokio::sync::{mpsc, watch};

const DANA: &str = "dana@example.com";
const WORK: &str = "dana@work.example";
const TEAM: &str = "team@group.calendar.google.com";
const MINUTE: i64 = 60;

struct World {
    rig: Rig,
    stand: Stand,
    calendar: Arc<GoogleCalendar>,
    /// When the card last asked for a round, by Core's clock.
    card_asked: Option<DateTime<Utc>>,
}

async fn world() -> World {
    let calendar = Arc::new(GoogleCalendar::default());
    let side = calendar.clone();
    let (mut rig, stand) = rig_with(|_| {}, move |request| side.answer(request)).await;
    calendar.of(stand.google.clone());
    calendar.account(DANA);
    calendar.account(WORK);
    let params = json!({"client_id": CLIENT, "secret": CLIENT_SECRET});
    rig.ok("calendar.set_client", params).await;
    let world = World {
        rig,
        stand,
        calendar,
        card_asked: None,
    };
    // The round of the new client, with no account to ask.
    world.asked(0).await;
    world
}

impl World {
    fn engine(&self) -> Arc<Engine> {
        self.rig.core.as_ref().unwrap().engine.clone()
    }

    fn now(&self) -> DateTime<Utc> {
        Utc::now() + TimeDelta::seconds(self.rig.cfg.clock_ahead.load(Ordering::SeqCst))
    }

    fn at(&self, seconds: i64) -> DateTime<Utc> {
        self.now() + TimeDelta::seconds(seconds)
    }

    /// A meeting of an account's own calendar, in seconds from now.
    fn meeting(&self, account: &str, uid: &str, title: &str, from: i64, to: i64) -> DateTime<Utc> {
        let (start, end) = (self.at(from), self.at(to));
        self.calendar
            .put(account, account, vec![event(uid, title, start, end)]);
        end
    }

    /// Waits until the loop has taken up the round that was asked for after `before`.
    async fn taken_up(&self, before: u64) {
        let engine = self.engine();
        let wait = async {
            while engine.calendar_asks() <= before {
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(20), wait)
            .await
            .expect("no round was asked for");
    }

    /// Waits for the rounds that run, with their waits of seconds not waited for.
    async fn settle(&self) {
        tokio::time::pause();
        self.engine().calendar_settle().await;
        tokio::time::resume();
    }

    /// Waits for the round that was asked for after `before`.
    async fn asked(&self, before: u64) {
        self.taken_up(before).await;
        self.settle().await;
    }

    fn asks(&self) -> u64 {
        self.engine().calendar_asks()
    }

    /// The clock goes on and nothing else.
    fn later(&self, seconds: i64) {
        self.rig
            .cfg
            .clock_ahead
            .fetch_add(seconds, Ordering::SeqCst);
    }

    /// Signs in and waits for the round that follows.
    async fn sign_in(&self, account: &str) -> String {
        let refresh = self.stand.google.refresh_token(CLIENT, account);
        let before = self.asks();
        self.add(account, &refresh).await;
        self.asked(before).await;
        refresh
    }

    async fn add(&self, account: &str, refresh: &str) {
        self.engine()
            .calendar_add_account(account, CLIENT, Secret::new(refresh.to_string()))
            .await
            .unwrap();
    }

    /// The clock goes on and Core ticks once.
    async fn step(&self, seconds: i64) {
        self.later(seconds);
        self.engine().calendar_tick();
        self.settle().await;
    }

    /// A round by the clock.
    async fn round(&self) {
        self.step(5 * MINUTE + 1).await;
    }

    async fn now_row(&mut self) -> Value {
        self.rig.ok("calendar.now", json!({})).await
    }

    async fn account(&mut self, account: &str) -> Value {
        let (before, now) = (self.asks(), self.now());
        let asks = self
            .card_asked
            .is_none_or(|at| now - at >= TimeDelta::seconds(60));
        let answer = self.rig.ok("calendar.accounts", json!({})).await;
        if asks {
            self.card_asked = Some(now);
            self.asked(before).await;
        }
        let all = answer["accounts"].as_array().unwrap().clone();
        all.into_iter().find(|a| a["account"] == account).unwrap()
    }

    fn hold(&self) -> Hold {
        self.engine().hold_get()
    }

    async fn settings(&mut self, change: impl FnOnce(&mut Value)) {
        let mut settings = self.rig.ok("settings.get", json!({})).await;
        change(&mut settings["calendar"]);
        let before = self.asks();
        self.rig
            .ok("settings.save", json!({"settings": settings}))
            .await;
        self.asked(before).await;
    }

    fn listen(&self) -> Ears {
        static NEXT: AtomicU64 = AtomicU64::new(1 << 40);
        let (tx, rx) = mpsc::channel(100_000);
        let kill = Arc::new(watch::channel(false).0);
        let bus = &self.rig.core.as_ref().unwrap().bus;
        bus.subscribe(NEXT.fetch_add(1, Ordering::SeqCst), tx, kill);
        Ears(rx)
    }

    fn update_notice(&self) {
        self.rig.core.as_ref().unwrap().bus.publish(&Event::Notice {
            kind: NoticeKind::UpdateAvailable,
            title: "Update available".into(),
            body: String::new(),
            session_id: None,
            connector: None,
            question_id: None,
        });
    }

    /// Stored sessions in this state, copies of one real one.
    async fn sessions(&mut self, names: &[&str], state: SessionState) {
        let id = id_of(&self.rig.scratch(json!({})).await);
        let store = self.rig.store();
        let one = store.get_session(&id).unwrap().unwrap();
        for name in names {
            let mut s = one.clone();
            s.id = name.to_string();
            s.name = name.to_string();
            s.state = state;
            store.upsert_session(&s).unwrap();
        }
    }
}

struct Ears(mpsc::Receiver<Line>);

impl Ears {
    fn all(&mut self) -> Vec<Value> {
        std::iter::from_fn(|| self.0.try_recv().ok())
            .map(|line| serde_json::from_str::<Value>(&line).unwrap()["params"].clone())
            .collect()
    }

    fn notices(&mut self, kind: &str) -> Vec<Value> {
        self.all()
            .into_iter()
            .filter(|e| e["type"] == "notice" && e["data"]["kind"] == kind)
            .map(|e| e["data"].clone())
            .collect()
    }

    fn changes(&mut self) -> usize {
        self.all()
            .iter()
            .filter(|e| e["type"] == "calendar_changed")
            .count()
    }
}

fn clock(at: DateTime<Utc>) -> String {
    at.with_timezone(&Local).format("%H:%M").to_string()
}

#[tokio::test]
async fn a_meeting_that_runs_holds_and_its_end_releases() {
    let w = world().await;
    let end = w.meeting(DANA, "a", "Sprint review", -5 * MINUTE, 25 * MINUTE);
    w.sign_in(DANA).await;
    let hold = w.hold();
    assert_eq!(hold.reason, Some(HoldReason::Meeting), "{hold:?}");
    assert_eq!(hold.until.unwrap().timestamp(), end.timestamp());
    let mut ears = w.listen();
    w.update_notice();
    w.step(26 * MINUTE).await;
    assert_eq!(w.hold(), Hold::default());
    let summary = ears.notices("hold_summary");
    assert_eq!(summary.len(), 1, "{summary:?}");
    assert_eq!(summary[0]["title"], "While you were in Sprint review");
}

#[tokio::test]
async fn only_calendars_that_are_on_are_asked() {
    let mut w = world().await;
    w.calendar.calendar(DANA, TEAM, "Team");
    w.sign_in(DANA).await;
    assert_eq!(w.calendar.asked(DANA, DANA), 1);
    assert_eq!(w.calendar.asked(DANA, TEAM), 0);
    w.settings(|c| {
        c["calendars"] = json!([
            {"account": DANA, "id": TEAM, "on": true},
            {"account": DANA, "id": DANA, "on": false},
        ])
    })
    .await;
    assert_eq!(w.calendar.asked(DANA, TEAM), 1);
    assert_eq!(w.calendar.asked(DANA, DANA), 1);
}

#[tokio::test]
async fn a_new_account_has_its_own_calendar_on_and_no_other() {
    let mut w = world().await;
    w.calendar.calendar(DANA, TEAM, "Team");
    w.sign_in(DANA).await;
    let account = w.account(DANA).await;
    assert_eq!(account["state"], "connected");
    assert_eq!(
        account["calendars"],
        json!([
            {"id": DANA, "name": DANA, "primary": true, "on": true},
            {"id": TEAM, "name": "Team", "primary": false, "on": false},
        ])
    );
}

#[tokio::test]
async fn five_minutes_between_rounds_and_one_at_a_time() {
    let w = world().await;
    // Each question wants a new token, which the stand-in can keep back.
    w.stand.google.lasts(30);
    w.sign_in(DANA).await;
    let first = w.calendar.asked(DANA, DANA);
    assert_eq!(first, 1);
    for _ in 0..4 {
        w.step(MINUTE).await;
    }
    assert_eq!(w.calendar.asked(DANA, DANA), 1);
    w.step(MINUTE + 1).await;
    assert_eq!(w.calendar.asked(DANA, DANA), 2);
    // The list only once an hour.
    assert_eq!(w.calendar.lists(DANA), 1);

    w.stand.google.hold();
    let tokens = w.stand.google.requests();
    for _ in 0..2 {
        w.rig.cfg.clock_ahead.fetch_add(301, Ordering::SeqCst);
        w.engine().calendar_tick();
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(w.stand.google.held(), 1);
    assert_eq!(w.stand.google.requests(), tokens + 1);
    w.stand.google.release();
    w.settle().await;
    // The one that was asked meanwhile came after it.
    assert_eq!(w.calendar.asked(DANA, DANA), 4);
}

#[tokio::test]
async fn the_card_opening_and_a_changed_choice_ask_at_once() {
    let mut w = world().await;
    w.sign_in(DANA).await;
    w.step(MINUTE).await;
    let before = w.calendar.asked(DANA, DANA);
    w.account(DANA).await;
    assert_eq!(w.calendar.asked(DANA, DANA), before + 1);
    // And the list again, whatever its age.
    assert_eq!(w.calendar.lists(DANA), 2);
    w.account(DANA).await;
    assert_eq!(w.calendar.asked(DANA, DANA), before + 1);
    w.settings(|c| c["focus_time"] = json!(true)).await;
    assert_eq!(w.calendar.asked(DANA, DANA), before + 2);
}

#[tokio::test]
async fn a_jump_of_the_clock_asks_at_once() {
    let w = world().await;
    w.sign_in(DANA).await;
    w.step(1).await;
    let before = w.calendar.asked(DANA, DANA);
    w.step(121 + 1).await;
    assert_eq!(w.calendar.asked(DANA, DANA), before + 1);
    w.step(MINUTE).await;
    assert_eq!(w.calendar.asked(DANA, DANA), before + 1);
    w.step(-3 * MINUTE).await;
    assert_eq!(w.calendar.asked(DANA, DANA), before + 2);
}

#[tokio::test]
async fn an_answer_older_than_an_hour_holds_nothing_and_says_so() {
    let w = world().await;
    w.meeting(DANA, "a", "Sprint review", -10 * MINUTE, 3 * 60 * MINUTE);
    let read = w.now();
    w.sign_in(DANA).await;
    assert!(w.hold().on);
    let mut ears = w.listen();
    w.calendar.fail(None, None, Failure::Down);
    w.step(59 * MINUTE).await;
    assert!(w.hold().on);
    assert!(ears.notices("connector_refused").is_empty());
    w.step(2 * MINUTE).await;
    assert_eq!(w.hold(), Hold::default());
    w.step(MINUTE).await;
    w.round().await;
    let said = ears.notices("connector_refused");
    assert_eq!(said.len(), 1, "{said:?}");
    assert_eq!(said[0]["connector"], "calendar");
    let expected = |at| {
        format!(
            "The calendar could not be read since {}. Notifications are not held.",
            clock(at)
        )
    };
    let body = said[0]["body"].as_str().unwrap();
    assert!(
        [expected(read), expected(read + TimeDelta::seconds(20))].contains(&body.to_string()),
        "{body}"
    );
    // Read again: held again.
    w.calendar.mend();
    w.round().await;
    assert!(w.hold().on);
}

#[tokio::test]
async fn google_limits_us() {
    for failure in [Failure::TooMany, Failure::UsageLimits, Failure::Down] {
        let mut w = world().await;
        w.sign_in(DANA).await;
        let before = w.calendar.requests().len();
        w.calendar.fail(None, None, failure);
        w.round().await;
        let tries = w.calendar.requests().split_off(before);
        let waits: Vec<u64> = tries
            .windows(2)
            .map(|two| (two[1].at - two[0].at).as_secs())
            .collect();
        assert_eq!(waits, [1, 2, 4, 8, 16, 32], "{failure:?}");
        w.round().await;
        assert_eq!(w.account(DANA).await["state"], "connected", "{failure:?}");
        // The card asked for one round more: the third.
        let account = w.account(DANA).await;
        assert_eq!(account["state"], "unreachable", "{failure:?}");
        assert_eq!(account["problem"], "Google cannot be reached.");
        assert_eq!(
            w.now_row().await["problem"],
            "dana@example.com cannot be read. Its meetings hold nothing."
        );
        w.calendar.mend();
        w.round().await;
        assert_eq!(w.account(DANA).await["state"], "connected");
    }
}

#[tokio::test]
async fn one_account_expired_and_one_fine() {
    let mut w = world().await;
    let refresh = w.sign_in(DANA).await;
    w.sign_in(WORK).await;
    let mut ears = w.listen();
    w.stand.google.end(&refresh);
    w.step(61 * MINUTE).await;
    w.meeting(WORK, "c", "Design talk", -MINUTE, 30 * MINUTE);
    assert_eq!(ears.notices("connector_refused").len(), 1);
    w.round().await;
    assert!(w.hold().on);
    assert_eq!(w.account(DANA).await["state"], "refused");
    assert_eq!(w.account(WORK).await["state"], "connected");
    let row = w.now_row().await;
    assert_eq!(row["meeting"]["title"], "Design talk");
    assert_eq!(
        row["problem"],
        "dana@example.com must sign in again. Its meetings hold nothing."
    );
}

#[tokio::test]
async fn a_401_is_asked_once_more_and_then_judged() {
    let mut w = world().await;
    w.sign_in(DANA).await;
    let tokens = w.stand.google.requests();
    w.calendar.fail_times(None, Failure::Unauthorized, 1);
    w.round().await;
    assert_eq!(w.stand.google.requests(), tokens + 1);
    assert_eq!(w.account(DANA).await["state"], "connected");
    w.calendar.fail(None, None, Failure::Unauthorized);
    let mut ears = w.listen();
    let before = w.calendar.requests().len();
    w.round().await;
    assert_eq!(w.calendar.requests().len(), before + 2);
    assert_eq!(w.account(DANA).await["state"], "refused");
    assert_eq!(ears.notices("connector_refused").len(), 1);
    // Not asked any more.
    w.round().await;
    assert_eq!(w.calendar.requests().len(), before + 2);
}

#[tokio::test]
async fn an_admin_who_blocks_is_named() {
    let mut w = world().await;
    w.sign_in(DANA).await;
    let mut ears = w.listen();
    w.calendar.fail(None, None, Failure::Blocked);
    w.round().await;
    let account = w.account(DANA).await;
    assert_eq!(account["state"], "refused");
    assert_eq!(
        account["problem"],
        format!("{BLOCKED_SENTENCE} Your administrator must allow this app.")
    );
    assert_eq!(ears.notices("connector_refused").len(), 1);
    assert_eq!(
        w.now_row().await["problem"],
        format!(
            "{DANA}: {BLOCKED_SENTENCE} Your administrator must allow this app. \
             Its meetings hold nothing."
        )
    );
}

#[tokio::test]
async fn an_api_that_is_off_is_named_and_asked_again() {
    let mut w = world().await;
    w.calendar.fail(None, None, Failure::NotEnabled);
    w.sign_in(DANA).await;
    let account = w.account(DANA).await;
    assert_eq!(account["state"], "unreachable");
    assert_eq!(
        account["problem"],
        "Switch on the Google Calendar API in your Google project."
    );
    let before = w.calendar.requests().len();
    w.round().await;
    assert_eq!(w.calendar.requests().len(), before + 1, "once a round");
    w.calendar.mend();
    w.round().await;
    assert_eq!(w.account(DANA).await["state"], "connected");
}

#[tokio::test]
async fn saving_the_client_takes_back_what_was_said_of_the_api() {
    let mut w = world().await;
    w.calendar.fail(None, None, Failure::NotEnabled);
    w.sign_in(DANA).await;
    assert_eq!(w.account(DANA).await["state"], "unreachable");
    let params = json!({"client_id": CLIENT, "secret": CLIENT_SECRET});
    let answer = w.rig.ok("calendar.set_client", params).await;
    assert_eq!(answer["accounts"][0]["state"], "connected", "{answer}");
}

#[tokio::test]
async fn an_answer_cut_after_its_first_page_counts_as_not_read() {
    let w = world().await;
    w.sign_in(DANA).await;
    let events = vec![
        event("a", "Sprint review", w.at(-MINUTE), w.at(30 * MINUTE)),
        event("b", "Design talk", w.at(40 * MINUTE), w.at(50 * MINUTE)),
    ];
    w.calendar.put(DANA, DANA, events);
    w.calendar.page_size(1);
    for failure in [Failure::NotFound, Failure::Down] {
        w.calendar.fail_later_pages(failure);
        w.round().await;
        assert_eq!(w.hold(), Hold::default(), "{failure:?}");
        w.calendar.mend();
    }
    w.round().await;
    assert!(w.hold().on);
}

#[tokio::test]
async fn a_calendar_that_cannot_be_read_leaves_the_others() {
    let mut w = world().await;
    w.calendar.calendar(DANA, TEAM, "Team");
    w.settings(|c| c["calendars"] = json!([{"account": DANA, "id": TEAM, "on": true}]))
        .await;
    w.calendar.fail(None, Some(DANA), Failure::NotFound);
    let team = vec![event(
        "a",
        "Sprint review",
        w.at(-MINUTE),
        w.at(30 * MINUTE),
    )];
    w.calendar.put(DANA, TEAM, team);
    w.sign_in(DANA).await;
    for _ in 0..3 {
        w.round().await;
    }
    assert!(w.hold().on);
    assert_eq!(w.account(DANA).await["state"], "connected");
}

#[tokio::test]
async fn the_switch_off_holds_nothing_and_the_row_stays() {
    let mut w = world().await;
    w.meeting(DANA, "a", "Sprint review", -MINUTE, 30 * MINUTE);
    w.sign_in(DANA).await;
    assert!(w.hold().on);
    w.settings(|c| c["hold"] = json!(false)).await;
    assert_eq!(w.hold(), Hold::default());
    assert_eq!(w.now_row().await["meeting"]["title"], "Sprint review");
}

#[tokio::test]
async fn a_removed_account_holds_no_more() {
    let mut w = world().await;
    w.meeting(DANA, "a", "Sprint review", -MINUTE, 30 * MINUTE);
    w.sign_in(DANA).await;
    assert!(w.hold().on);
    let before = w.asks();
    w.rig
        .ok("calendar.remove_account", json!({"account": DANA}))
        .await;
    w.asked(before).await;
    assert_eq!(w.hold(), Hold::default());
    assert_eq!(w.now_row().await, json!({}));
}

#[tokio::test]
async fn a_start_of_core_ends_no_hold_before_the_first_round() {
    let mut w = world().await;
    w.meeting(DANA, "a", "Sprint review", -MINUTE, 30 * MINUTE);
    w.sign_in(DANA).await;
    w.update_notice();
    w.rig.ok("system.ping", json!({})).await;
    w.rig.stop_core().await;
    w.stand.google.hold();
    w.rig.start_core().await;
    let mut ears = w.listen();
    tokio::time::sleep(Duration::from_millis(200)).await;
    w.engine().calendar_tick();
    assert!(w.hold().on);
    assert!(ears.notices("hold_summary").is_empty());
    w.stand.google.release();
    w.settle().await;
    assert_eq!(w.hold().held, 1);
    assert!(ears.notices("hold_summary").is_empty());
}

#[tokio::test]
async fn the_word_before_comes_once_and_only_when_agents_wait() {
    let mut w = world().await;
    let end = w.meeting(DANA, "a", "Sprint review", 9 * MINUTE, 39 * MINUTE);
    let mut ears = w.listen();
    w.sign_in(DANA).await;
    assert!(ears.notices("meeting_soon").is_empty(), "none waits");
    w.sessions(&["api-retry"], SessionState::WaitingOnMe).await;
    w.rig
        .cfg
        .clock_ahead
        .fetch_add(5 * MINUTE, Ordering::SeqCst);
    w.engine().calendar_tick();
    let said = ears.notices("meeting_soon");
    assert_eq!(said.len(), 1, "{said:?}");
    assert_eq!(said[0]["title"], "Sprint review in 4 minutes");
    assert_eq!(
        said[0]["body"],
        format!(
            "1 agent waits for you: api-retry. They wait until {}.",
            clock(end)
        )
    );
    assert!(said[0]["session_id"].is_null());
    assert!(said[0].get("connector").is_none_or(Value::is_null));
    w.settle().await;
    w.step(MINUTE).await;
    assert!(ears.notices("meeting_soon").is_empty(), "told already");

    w.sessions(&["docs-fix", "c", "d", "e"], SessionState::WaitingOnMe)
        .await;
    w.meeting(DANA, "b", "Design talk", 8 * MINUTE, 20 * MINUTE);
    w.round().await;
    let said = ears.notices("meeting_soon");
    assert_eq!(said.len(), 1, "{said:?}");
    let body = said[0]["body"].as_str().unwrap();
    assert!(body.starts_with("5 agents wait for you: "), "{body}");
    let names = body.split(": ").nth(1).unwrap().split(". ").next().unwrap();
    assert_eq!(names.split(", ").count(), 3, "{body}");

    w.settings(|c| c["before_minutes"] = json!(0)).await;
    w.meeting(DANA, "c", "Planning", 8 * MINUTE, 20 * MINUTE);
    w.round().await;
    assert!(ears.notices("meeting_soon").is_empty());
}

#[tokio::test]
async fn the_row_says_free_then_in_a_meeting() {
    let mut w = world().await;
    let start = w.at(48 * MINUTE);
    let end = w.meeting(DANA, "a", "Sprint review", 48 * MINUTE, 78 * MINUTE);
    w.sign_in(DANA).await;
    let row = w.now_row().await;
    assert_eq!(row["free_minutes"], 48, "{row}");
    assert_eq!(row["next"]["title"], "Sprint review");
    assert_eq!(
        row["next"]["join_url"],
        "https://meet.google.com/abc-defg-hij"
    );
    let time = |v: &Value| v.as_str().unwrap().parse::<DateTime<Utc>>().unwrap();
    assert_eq!(time(&row["next"]["start"]).timestamp(), start.timestamp());
    assert_eq!(time(&row["next"]["end"]).timestamp(), end.timestamp());
    assert!(row.get("meeting").is_none() && row.get("problem").is_none());

    w.rig
        .cfg
        .clock_ahead
        .fetch_add(50 * MINUTE, Ordering::SeqCst);
    let row = w.now_row().await;
    assert_eq!(row["meeting"]["title"], "Sprint review");
    assert_eq!(time(&row["meeting"]["until"]).timestamp(), end.timestamp());
    assert!(row.get("next").is_none());

    w.meeting(DANA, "b", "Planning", 180 * MINUTE, 200 * MINUTE);
    w.round().await;
    assert_eq!(w.now_row().await, json!({}));
}

#[tokio::test]
async fn a_quiet_hour_sends_no_calendar_changed() {
    let w = world().await;
    w.sign_in(DANA).await;
    w.round().await;
    let mut ears = w.listen();
    for _ in 0..12 {
        w.round().await;
    }
    assert_eq!(ears.changes(), 0);
    w.meeting(DANA, "a", "Sprint review", 30 * MINUTE, 60 * MINUTE);
    w.round().await;
    assert_eq!(ears.changes(), 1, "the row has a next meeting");
    w.step(MINUTE).await;
    assert_eq!(ears.changes(), 0, "minutes that passed are no change");
}

/// Waits, in real time, for what a round that hangs does not let `settle` wait for.
async fn until(what: &str, mut check: impl FnMut() -> bool) {
    common::direct::until(what, &mut check).await;
}

#[tokio::test]
async fn a_sleep_says_nothing_when_the_first_round_works() {
    let w = world().await;
    w.meeting(DANA, "a", "Sprint review", -10 * MINUTE, 3 * 60 * MINUTE);
    w.sign_in(DANA).await;
    let mut ears = w.listen();
    w.step(70 * MINUTE).await;
    assert!(w.hold().on);
    assert!(ears.notices("connector_refused").is_empty());
}

#[tokio::test]
async fn an_old_answer_is_said_only_when_the_next_round_has_ended() {
    let w = world().await;
    w.meeting(DANA, "a", "Sprint review", -10 * MINUTE, 3 * 60 * MINUTE);
    w.sign_in(DANA).await;
    let mut ears = w.listen();
    w.calendar.fail(None, None, Failure::Down);
    w.later(61 * MINUTE);
    w.engine().calendar_tick();
    assert!(!w.hold().on);
    assert!(ears.notices("connector_refused").is_empty(), "too soon");
    w.settle().await;
    assert_eq!(ears.notices("connector_refused").len(), 1);
}

#[tokio::test]
async fn an_answer_is_as_old_as_its_asking() {
    let w = world().await;
    // Each question wants a new token, which the stand-in can keep back.
    w.stand.google.lasts(30);
    w.sign_in(DANA).await;
    w.meeting(DANA, "a", "Sprint review", -MINUTE, 3 * 60 * MINUTE);
    w.stand.google.hold();
    w.later(5 * MINUTE + 1);
    w.engine().calendar_tick();
    until("the token is asked", || w.stand.google.held() == 1).await;
    w.later(61 * MINUTE);
    w.stand.google.release();
    w.settle().await;
    assert_eq!(w.hold(), Hold::default());
}

#[tokio::test]
async fn an_answer_from_the_future_is_not_trusted() {
    let mut w = world().await;
    w.meeting(DANA, "a", "Sprint review", -30 * MINUTE, 3 * 60 * MINUTE);
    w.sign_in(DANA).await;
    assert!(w.hold().on);
    w.calendar.fail(None, None, Failure::Down);
    w.step(-10 * MINUTE).await;
    assert_eq!(w.hold(), Hold::default());
    assert!(w.now_row().await.get("meeting").is_none());
}

#[tokio::test]
async fn the_word_before_waits_for_the_end_of_a_hold() {
    let mut w = world().await;
    w.meeting(DANA, "a", "Sprint review", 9 * MINUTE, 39 * MINUTE);
    w.sessions(&["api-retry"], SessionState::WaitingOnMe).await;
    let mut ears = w.listen();
    w.engine().hold_start(60).unwrap();
    w.sign_in(DANA).await;
    assert!(ears.notices("meeting_soon").is_empty());
    w.later(MINUTE);
    w.engine().hold_release().unwrap();
    w.engine().calendar_tick();
    let said = ears.notices("meeting_soon");
    assert_eq!(said.len(), 1, "{said:?}");
    assert_eq!(said[0]["title"], "Sprint review in 8 minutes");
}

#[tokio::test]
async fn the_word_before_that_nobody_hears_is_said_later() {
    let mut w = world().await;
    w.meeting(DANA, "a", "Sprint review", 9 * MINUTE, 39 * MINUTE);
    w.sessions(&["api-retry"], SessionState::WaitingOnMe).await;
    w.sign_in(DANA).await;
    let mut ears = w.listen();
    w.engine().calendar_tick();
    assert_eq!(ears.notices("meeting_soon").len(), 1);
}

#[tokio::test]
async fn a_meeting_that_is_moved_is_said_for_its_new_time() {
    let mut w = world().await;
    w.sessions(&["api-retry"], SessionState::WaitingOnMe).await;
    w.meeting(DANA, "a", "Sprint review", 9 * MINUTE, 39 * MINUTE);
    let mut ears = w.listen();
    w.sign_in(DANA).await;
    assert_eq!(ears.notices("meeting_soon").len(), 1);
    w.meeting(DANA, "a", "Sprint review", 30 * MINUTE, 60 * MINUTE);
    w.round().await;
    assert!(ears.notices("meeting_soon").is_empty());
    w.step(17 * MINUTE).await;
    assert_eq!(ears.notices("meeting_soon").len(), 1);
}

#[tokio::test]
async fn an_account_that_hangs_delays_no_other() {
    let w = world().await;
    w.sign_in(WORK).await;
    // Asked again and again, with waits of real seconds.
    w.calendar.fail(Some(WORK), None, Failure::Down);
    w.later(5 * MINUTE + 1);
    let before = w.calendar.asked(WORK, WORK);
    w.engine().calendar_tick();
    until("work is asked", || w.calendar.asked(WORK, WORK) > before).await;
    // A new sign-in does not wait for it.
    w.meeting(DANA, "a", "Sprint review", -MINUTE, 25 * MINUTE);
    let refresh = w.stand.google.refresh_token(CLIENT, DANA);
    w.add(DANA, &refresh).await;
    until("dana holds", || w.hold().on).await;
    // Nor does the end of the hold.
    let mut ears = w.listen();
    w.update_notice();
    w.later(26 * MINUTE);
    w.engine().calendar_tick();
    assert_eq!(w.hold(), Hold::default());
    assert_eq!(ears.notices("hold_summary").len(), 1);
}

#[tokio::test]
async fn a_start_waits_for_the_calendar_that_is_not_read_yet() {
    let mut w = world().await;
    w.calendar.calendar(DANA, TEAM, "Team");
    w.settings(|c| c["calendars"] = json!([{"account": DANA, "id": TEAM, "on": true}]))
        .await;
    let team = vec![event(
        "a",
        "Sprint review",
        w.at(-MINUTE),
        w.at(30 * MINUTE),
    )];
    w.calendar.put(DANA, TEAM, team);
    w.sign_in(DANA).await;
    w.update_notice();
    w.rig.ok("system.ping", json!({})).await;
    w.rig.stop_core().await;
    w.calendar.fail(None, Some(TEAM), Failure::Down);
    let before = w.calendar.asked(DANA, DANA);
    w.rig.start_core().await;
    let mut ears = w.listen();
    until("the own calendar is read", || {
        w.calendar.asked(DANA, DANA) > before
    })
    .await;
    w.engine().calendar_tick();
    assert!(w.hold().on);
    assert!(ears.notices("hold_summary").is_empty());
    w.calendar.mend();
    w.settle().await;
    assert_eq!(w.hold().held, 1);
    assert!(ears.notices("hold_summary").is_empty());
}

#[tokio::test]
async fn each_calendar_is_tried_once_before_one_is_tried_again() {
    let mut w = world().await;
    w.calendar.calendar(DANA, TEAM, "Team");
    w.calendar.reverse(DANA);
    w.settings(|c| c["calendars"] = json!([{"account": DANA, "id": TEAM, "on": true}]))
        .await;
    w.sign_in(DANA).await;
    let team = vec![event(
        "a",
        "Sprint review",
        w.at(-MINUTE),
        w.at(30 * MINUTE),
    )];
    w.calendar.put(DANA, TEAM, team);
    w.calendar.fail(None, Some(DANA), Failure::Down);
    let before = w.calendar.requests().len();
    w.round().await;
    let asked: Vec<String> = w
        .calendar
        .requests()
        .split_off(before)
        .into_iter()
        .filter_map(|r| r.calendar)
        .collect();
    // The primary one first, and it alone again.
    assert_eq!(asked[..3], [DANA, TEAM, DANA]);
    assert_eq!(asked.iter().filter(|c| *c == TEAM).count(), 1);
    assert!(w.hold().on);
    // The round counts as failed all the same.
    w.round().await;
    w.round().await;
    assert_eq!(w.account(DANA).await["state"], "unreachable");
}

#[tokio::test]
async fn a_list_that_cannot_be_read_leaves_the_known_one() {
    let mut w = world().await;
    w.sign_in(DANA).await;
    w.meeting(DANA, "a", "Sprint review", -MINUTE, 30 * MINUTE);
    w.calendar.fail_list(Failure::Down);
    let events = w.calendar.asked(DANA, DANA);
    w.step(61 * MINUTE).await;
    assert!(w.calendar.asked(DANA, DANA) > events, "with the known list");
    w.round().await;
    w.round().await;
    assert!(w.calendar.lists(DANA) > 1);
    assert_eq!(w.account(DANA).await["state"], "unreachable");
    assert_eq!(w.account(DANA).await["calendars"][0]["id"], DANA);
}

#[tokio::test]
async fn a_round_with_no_calendar_that_can_be_read_has_failed() {
    let mut w = world().await;
    w.sign_in(DANA).await;
    w.calendar.fail(None, Some(DANA), Failure::NotFound);
    for _ in 0..3 {
        w.round().await;
    }
    assert_eq!(w.account(DANA).await["state"], "unreachable");
}

#[tokio::test]
async fn a_calendar_that_is_off_is_forgotten() {
    let mut w = world().await;
    w.calendar.calendar(DANA, TEAM, "Team");
    let team = vec![event(
        "a",
        "Sprint review",
        w.at(-MINUTE),
        w.at(30 * MINUTE),
    )];
    w.calendar.put(DANA, TEAM, team);
    w.settings(|c| c["calendars"] = json!([{"account": DANA, "id": TEAM, "on": true}]))
        .await;
    w.sign_in(DANA).await;
    assert!(w.hold().on);
    w.settings(|c| c["calendars"] = json!([])).await;
    w.calendar.fail(None, Some(TEAM), Failure::Down);
    w.settings(|c| c["calendars"] = json!([{"account": DANA, "id": TEAM, "on": true}]))
        .await;
    assert_eq!(w.hold(), Hold::default());
    assert!(w.now_row().await.get("meeting").is_none());
}

#[tokio::test]
async fn a_new_login_starts_with_no_failures() {
    let mut w = world().await;
    w.sign_in(DANA).await;
    w.calendar.fail(None, None, Failure::Down);
    w.round().await;
    w.round().await;
    w.later(MINUTE);
    w.sign_in(DANA).await;
    w.round().await;
    assert_eq!(w.account(DANA).await["state"], "connected");
}

#[tokio::test]
async fn a_removal_during_a_round_leaves_nothing() {
    let mut w = world().await;
    w.stand.google.lasts(30);
    w.sign_in(DANA).await;
    w.meeting(DANA, "a", "Sprint review", -MINUTE, 30 * MINUTE);
    w.stand.google.hold();
    w.later(5 * MINUTE + 1);
    w.engine().calendar_tick();
    until("the token is asked", || w.stand.google.held() == 1).await;
    w.rig
        .ok("calendar.remove_account", json!({"account": DANA}))
        .await;
    w.stand.google.release();
    w.settle().await;
    assert_eq!(w.hold(), Hold::default());
    assert_eq!(w.now_row().await, json!({}));
}

#[tokio::test]
async fn a_stop_during_a_round_leaves_none_running() {
    let mut w = world().await;
    w.stand.google.lasts(30);
    w.sign_in(DANA).await;
    w.stand.google.hold();
    w.later(5 * MINUTE + 1);
    w.engine().calendar_tick();
    until("the token is asked", || w.stand.google.held() == 1).await;
    let engine = w.engine();
    w.rig.ok("system.ping", json!({})).await;
    w.rig.stop_core().await;
    tokio::time::timeout(Duration::from_secs(10), engine.calendar_settle())
        .await
        .expect("a round still counts as running");
    w.stand.google.release();
}

#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Log {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn files(dir: &std::path::Path) -> String {
    let mut all = String::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            all.push_str(&files(&path));
        } else if let Ok(bytes) = std::fs::read(&path) {
            all.push_str(&String::from_utf8_lossy(&bytes));
        }
    }
    all
}

#[tokio::test]
async fn no_title_is_in_a_log_or_a_file() {
    let log = Log::default();
    let sink = log.clone();
    tracing::subscriber::set_global_default(
        tracing_subscriber::fmt()
            .with_max_level(tracing::Level::TRACE)
            .with_writer(move || sink.clone())
            .finish(),
    )
    .unwrap();
    let mut w = world().await;
    w.sessions(&["api-retry"], SessionState::WaitingOnMe).await;
    w.meeting(
        DANA,
        "a",
        "Marker-title-of-a-stranger",
        5 * MINUTE,
        3 * 60 * MINUTE,
    );
    w.sign_in(DANA).await;
    w.step(6 * MINUTE).await;
    assert!(w.hold().on);
    w.update_notice();
    w.calendar.fail(None, None, Failure::Down);
    w.step(61 * MINUTE).await;
    tracing::info!("the log works");
    let text = String::from_utf8_lossy(&log.0.lock().unwrap()).into_owned();
    assert!(text.contains("the log works"));
    assert!(!text.contains("Marker-title"), "a title is in the log");
    assert!(!files(&w.rig.cfg.data_dir).contains("Marker-title"));
}

#[tokio::test]
async fn without_a_client_a_tick_asks_for_no_round() {
    let (mut rig, _stand) = rig_with(|_| {}, |_| None).await;
    rig.ok("system.ping", json!({})).await;
    let engine = rig.core.as_ref().unwrap().engine.clone();
    engine.calendar_tick();
    assert_eq!(engine.calendar_asks(), 0);
}

#[tokio::test]
async fn a_disconnect_ends_the_hold_and_the_ticks_after_it_ask_nothing() {
    let mut w = world().await;
    w.meeting(DANA, "a", "Sprint review", -MINUTE, 30 * MINUTE);
    w.sign_in(DANA).await;
    assert!(w.hold().on);
    let before = w.asks();
    w.rig
        .ok("calendar.set_client", json!({"client_id": ""}))
        .await;
    w.asked(before).await;
    let before = w.asks();
    w.step(10 * MINUTE).await;
    assert_eq!(w.hold(), Hold::default());
    assert_eq!(w.asks(), before);
}
