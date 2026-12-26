//! The loop that asks Google and hands the running meeting to the hold.
//!
//! The tick and the asking are apart: a tick only works from what is in memory, so a slow or
//! failing account delays neither it nor the end of a hold.

use super::super::MeetingHold;
use super::*;
use chrono::TimeDelta;
use std::collections::HashMap;
use std::time::Duration;
use switchyard_intake::calendar::{self as reading, CalendarEvent, GoogleError, MeetingRules};
use switchyard_intake::HttpRequest;
use switchyard_proto::NoticeKind;
use tokio::sync::watch;
use tokio::task::JoinSet;
use tokio::time::Instant;

const TICK: Duration = Duration::from_secs(30);
const EVERY: TimeDelta = TimeDelta::minutes(5);
/// A tick further than this from the one before it follows a sleep or a new time.
const JUMP: TimeDelta = TimeDelta::minutes(2);
const LIST_EVERY: TimeDelta = TimeDelta::hours(1);
/// An answer older than this holds nothing.
const TRUSTED: TimeDelta = TimeDelta::minutes(60);
const AHEAD: TimeDelta = TimeDelta::hours(4);
const PER_ACCOUNT: Duration = Duration::from_secs(90);
const LONGEST_WAIT: Duration = Duration::from_secs(64);
const PAGES: usize = 10;
/// Rounds that fail one after another before the account says so.
const FAILED_ROUNDS: u32 = 3;
pub(super) const UNREACHABLE: &str = "Google cannot be reached.";
pub(super) const NOT_ENABLED: &str = "Switch on the Google Calendar API in your Google project.";

#[derive(Default)]
pub(crate) struct Kept {
    run: Mutex<Run>,
    /// `true` while a round runs.
    busy: watch::Sender<bool>,
    /// One evaluation at a time, so that the hold is never given an older state after a newer one.
    evaluating: Mutex<()>,
    /// By the account's name in small letters.
    accounts: Mutex<HashMap<String, Account>>,
}

#[derive(Default)]
struct Run {
    running: bool,
    /// Asked for while a round ran.
    again: bool,
    started: Option<DateTime<Utc>>,
    ticked: Option<DateTime<Utc>>,
    /// The first round since Core started has ended.
    first_done: bool,
    /// The meeting of the last evaluation was held.
    holding: bool,
    /// The hold was given a meeting since Core started.
    gave: bool,
}

#[derive(Default)]
struct Account {
    login: Option<DateTime<Utc>>,
    listed_at: Option<DateTime<Utc>>,
    failed: u32,
    /// What was last read of each calendar, by its id.
    calendars: HashMap<String, Read>,
}

struct Read {
    events: Vec<CalendarEvent>,
    at: DateTime<Utc>,
    /// The owner was told that it is too old.
    said_old: bool,
}

/// What the calendar says now.
pub(super) struct Meetings {
    pub(super) rules: MeetingRules,
    /// Of the answers that are still trusted.
    pub(super) meetings: Vec<CalendarEvent>,
}

/// One account's part of a round.
struct Asking {
    account: String,
    wait: Duration,
    deadline: Instant,
}

/// Why an account's round ends early.
enum Stop {
    /// Google could not be asked: counted.
    Failed,
    NotEnabled,
    /// Already noted, or nothing to note.
    Noted,
    /// Only what was asked for cannot be read.
    Unreadable,
}

pub(crate) async fn calendar_loop(engine: Arc<Engine>) {
    let mut stop = engine.stop.subscribe();
    let mut every = tokio::time::interval(TICK);
    every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            _ = every.tick() => engine.calendar_tick(),
            _ = engine.calendar.wanted.notified() => engine.calendar_ask(),
            _ = stop.changed() => return,
        }
    }
}

impl Engine {
    /// Ends and begins the holds from what is known, and asks Google when it is time.
    pub fn calendar_tick(&self) {
        let due = {
            let now = self.now();
            let mut run = self.calendar.rounds.run.lock().unwrap();
            let jumped = run.ticked.is_some_and(|last| (now - last).abs() > JUMP);
            run.ticked = Some(now);
            jumped || run.started.is_none_or(|at| now - at >= EVERY)
        };
        if due {
            self.calendar_ask();
        } else {
            self.calendar_evaluate();
        }
    }

    /// Waits until no round runs.
    pub async fn calendar_settle(&self) {
        let mut busy = self.calendar.rounds.busy.subscribe();
        let _ = busy.wait_for(|busy| !busy).await;
    }

    /// A round now, or after the one that runs.
    fn calendar_ask(&self) {
        // A switch or a removed account counts at once.
        self.calendar_evaluate();
        let kept = &self.calendar.rounds;
        {
            let mut run = kept.run.lock().unwrap();
            if run.running {
                run.again = true;
                return;
            }
            run.running = true;
            run.started = Some(self.now());
            kept.busy.send_replace(true);
        }
        let engine = self.arc();
        let mut stop = self.stop.subscribe();
        tokio::spawn(async move {
            tokio::select! {
                _ = engine.calendar_rounds() => {}
                _ = stop.changed() => {}
            }
        });
    }

    async fn calendar_rounds(self: &Arc<Self>) {
        let kept = &self.calendar.rounds;
        loop {
            self.calendar_round().await;
            kept.run.lock().unwrap().first_done = true;
            self.calendar_evaluate();
            let mut run = kept.run.lock().unwrap();
            if !std::mem::take(&mut run.again) {
                run.running = false;
                kept.busy.send_replace(false);
                return;
            }
            run.started = Some(self.now());
        }
    }

    /// Asks every account that does not have to sign in again, each by itself.
    async fn calendar_round(self: &Arc<Self>) {
        let file = accounts::CalendarFile::load(&self.cfg.data_dir);
        let asked: Vec<String> = {
            let seen = self.calendar.seen.lock().unwrap();
            file.accounts
                .iter()
                .filter(|stored| {
                    let known = seen.accounts.get(&stored.account);
                    accounts::account_state(stored, known).0 != ConnectorState::Refused
                })
                .map(|stored| stored.account.clone())
                .collect()
        };
        let mut all = JoinSet::new();
        for account in asked {
            let engine = self.clone();
            all.spawn(async move { engine.calendar_ask_account(account).await });
        }
        while all.join_next().await.is_some() {}
    }

    async fn calendar_ask_account(&self, account: String) {
        let mut asking = Asking {
            account,
            wait: Duration::from_secs(1),
            deadline: Instant::now() + PER_ACCOUNT,
        };
        let read = tokio::time::timeout_at(asking.deadline, self.calendar_read(&mut asking))
            .await
            .unwrap_or(Err(Stop::Failed));
        let account = asking.account;
        match read {
            Ok(()) => {
                self.calendar_failed_rounds(&account, false);
                self.calendar_say(&account, ConnectorState::Connected, None);
            }
            Err(Stop::Failed | Stop::Unreadable) => {
                if self.calendar_failed_rounds(&account, true) >= FAILED_ROUNDS {
                    let unreachable = ConnectorState::Unreachable;
                    self.calendar_say(&account, unreachable, Some(UNREACHABLE));
                }
            }
            Err(Stop::NotEnabled) => {
                let unreachable = ConnectorState::Unreachable;
                self.calendar_say(&account, unreachable, Some(NOT_ENABLED));
            }
            Err(Stop::Noted) => {}
        }
        self.calendar_evaluate();
    }

    fn calendar_failed_rounds(&self, account: &str, failed: bool) -> u32 {
        let mut kept = self.calendar.rounds.accounts.lock().unwrap();
        let entry = kept.entry(account.to_lowercase()).or_default();
        entry.failed = if failed { entry.failed + 1 } else { 0 };
        entry.failed
    }

    /// Writes what the loop found about an account. A `refused` and a problem that the
    /// accounts put there (a wrong client, the key store) stay.
    fn calendar_say(&self, account: &str, state: ConnectorState, problem: Option<&str>) {
        let mut seen = self.calendar.seen.lock().unwrap();
        // Under the lock: a removal saves the file before it forgets what was seen.
        if !self.calendar_has(account) {
            return;
        }
        let entry = seen.accounts.entry(account.to_string()).or_default();
        let ours = |p: &str| p == UNREACHABLE || p == NOT_ENABLED;
        if entry.state == ConnectorState::Refused
            || entry.problem.as_deref().is_some_and(|p| !ours(p))
        {
            return;
        }
        entry.state = state;
        entry.problem = problem.map(str::to_string);
    }

    fn calendar_has(&self, account: &str) -> bool {
        self.calendar_login(account).is_some()
    }

    /// The list of an account's calendars when it is old, and the events of those that are on.
    async fn calendar_read(&self, asking: &mut Asking) -> Result<(), Stop> {
        if self.calendar_list_is_due(&asking.account) {
            self.calendar_read_list(asking).await?;
        }
        let calendars: Vec<(String, bool)> = {
            let seen = self.calendar.seen.lock().unwrap();
            let known = seen.accounts.get(&asking.account);
            let calendars = known.into_iter().flat_map(|k| &k.calendars);
            calendars.map(|c| (c.id.clone(), c.primary)).collect()
        };
        for (id, primary) in calendars {
            if !self.calendar_has(&asking.account) {
                return Ok(());
            }
            if !accounts::calendar_is_on(&self.settings(), &asking.account, &id, primary) {
                continue;
            }
            match self.calendar_read_events(asking, &id).await {
                Ok(events) => {
                    self.calendar_keep(&asking.account, &id, primary, events);
                    self.calendar_evaluate();
                }
                Err(Stop::Unreadable) => {}
                Err(stop) => return Err(stop),
            }
        }
        Ok(())
    }

    fn calendar_keep(&self, account: &str, id: &str, primary: bool, events: Vec<CalendarEvent>) {
        // By the file: what was seen may still name an account that is gone.
        if !self.calendar_has(account)
            || !accounts::calendar_is_on(&self.settings(), account, id, primary)
        {
            return;
        }
        let read = Read {
            events,
            at: self.now(),
            said_old: false,
        };
        let mut kept = self.calendar.rounds.accounts.lock().unwrap();
        let entry = kept.entry(account.to_lowercase()).or_default();
        entry.calendars.insert(id.to_string(), read);
    }

    fn calendar_list_is_due(&self, account: &str) -> bool {
        let login = self.calendar_login(account);
        let listed_at = {
            let kept = self.calendar.rounds.accounts.lock().unwrap();
            let entry = kept.get(&account.to_lowercase());
            entry.filter(|e| e.login == login).and_then(|e| e.listed_at)
        };
        let Some(listed_at) = listed_at else {
            return true;
        };
        let seen = self.calendar.seen.lock().unwrap();
        let empty = seen
            .accounts
            .get(account)
            .is_none_or(|a| a.calendars.is_empty());
        empty
            || self.now() - listed_at >= LIST_EVERY
            // The card was opened since.
            || seen.card_asked.is_some_and(|asked| asked > listed_at)
    }

    async fn calendar_read_list(&self, asking: &mut Asking) -> Result<(), Stop> {
        let login = self.calendar_login(&asking.account);
        let listed_at = self.now();
        let mut calendars = Vec::new();
        let mut page = None;
        for _ in 0..PAGES {
            let request = reading::calendar_list_request(&self.cfg.google.api, page.as_deref());
            let body = self.calendar_question(asking, request).await?;
            let read = reading::calendar_list(&body).map_err(|_| Stop::Failed)?;
            calendars.extend(read.items);
            page = read.next;
            if page.is_none() {
                break;
            }
        }
        // What was not read whole counts as not read.
        if page.is_some() {
            return Err(Stop::Failed);
        }
        {
            let mut seen = self.calendar.seen.lock().unwrap();
            if !self.calendar_has(&asking.account) {
                return Err(Stop::Noted);
            }
            let entry = seen.accounts.entry(asking.account.clone()).or_default();
            entry.calendars = calendars
                .iter()
                .map(|c| CalendarSeen {
                    id: c.id.clone(),
                    name: c.name.clone(),
                    primary: c.primary,
                })
                .collect();
        }
        let mut kept = self.calendar.rounds.accounts.lock().unwrap();
        let entry = kept.entry(asking.account.to_lowercase()).or_default();
        entry.login = login;
        entry.listed_at = Some(listed_at);
        entry
            .calendars
            .retain(|id, _| calendars.iter().any(|c| c.id == *id));
        Ok(())
    }

    async fn calendar_read_events(
        &self,
        asking: &mut Asking,
        calendar: &str,
    ) -> Result<Vec<CalendarEvent>, Stop> {
        let from = self.now();
        let mut events = Vec::new();
        let mut page = None;
        for _ in 0..PAGES {
            let api = &self.cfg.google.api;
            let request =
                reading::events_request(api, calendar, from, from + AHEAD, page.as_deref());
            let body = self.calendar_question(asking, request).await?;
            let read = reading::events(&body).map_err(|_| Stop::Unreadable)?;
            events.extend(read.items);
            page = read.next;
            if page.is_none() {
                return Ok(events);
            }
        }
        Err(Stop::Unreadable)
    }

    /// One question to the calendar, asked again while Google limits or cannot answer.
    async fn calendar_question(
        &self,
        asking: &mut Asking,
        request: HttpRequest,
    ) -> Result<String, Stop> {
        let mut asked_anew = false;
        loop {
            // Before the question, so that an old answer does not end a fresh login.
            let Some(login) = self.calendar_login(&asking.account) else {
                return Err(Stop::Noted);
            };
            match self.calendar_access_token(&asking.account).await {
                Ok(token) => {
                    let bearer = format!("Bearer {}", token.expose());
                    let sent = request.clone().header("Authorization", bearer);
                    // No answer is as a server that is down.
                    if let Ok(response) = self.http.send(sent).await {
                        let body = String::from_utf8_lossy(&response.body);
                        if (200..300).contains(&response.status) {
                            self.calendar.seen.lock().unwrap().checked_at = Some(self.now());
                            return Ok(body.into_owned());
                        }
                        match reading::google_error(response.status, &body) {
                            GoogleError::Expired if !asked_anew => {
                                asked_anew = true;
                                self.calendar_forget_token(&asking.account);
                                continue;
                            }
                            GoogleError::Expired => {
                                let why = LoginEnd::Expired;
                                self.calendar_login_ended(&asking.account, login, why).await;
                                return Err(Stop::Noted);
                            }
                            GoogleError::Blocked(said) => {
                                let why = LoginEnd::Blocked(oauth::sentence(&said, &[&token]));
                                self.calendar_login_ended(&asking.account, login, why).await;
                                return Err(Stop::Noted);
                            }
                            GoogleError::NotEnabled => return Err(Stop::NotEnabled),
                            GoogleError::Limited => {}
                            GoogleError::Other(status) if status >= 500 => {}
                            GoogleError::Other(_) => return Err(Stop::Unreadable),
                        }
                    }
                }
                Err(CalendarError::Limited | CalendarError::Unreachable(_)) => {}
                // Noted by the accounts.
                Err(_) => return Err(Stop::Noted),
            }
            if Instant::now() + asking.wait >= asking.deadline {
                return Err(Stop::Failed);
            }
            tokio::time::sleep(asking.wait).await;
            asking.wait = (asking.wait * 2).min(LONGEST_WAIT);
        }
    }

    /// Whether a calendar was read since Core started. Without one the hold is left alone.
    fn calendar_answered(&self) -> bool {
        let kept = self.calendar.rounds.accounts.lock().unwrap();
        kept.values().any(|account| !account.calendars.is_empty())
    }

    /// The events of the calendars that are on, of the accounts that are signed in. With
    /// `trusted` those of the answers that are young enough, else of the others.
    fn calendar_events(&self, trusted: bool) -> Vec<(String, String, CalendarEvent)> {
        let now = self.now();
        let settings = self.settings();
        let file = accounts::CalendarFile::load(&self.cfg.data_dir);
        // The accounts that may hold, each with the id of its primary calendar.
        let signed_in: Vec<(String, Option<String>)> = {
            let seen = self.calendar.seen.lock().unwrap();
            file.accounts
                .iter()
                .filter_map(|stored| {
                    let known = seen.accounts.get(&stored.account);
                    if accounts::account_state(stored, known).0 == ConnectorState::Refused {
                        return None;
                    }
                    let mut calendars = known.into_iter().flat_map(|k| &k.calendars);
                    let primary = calendars.find(|c| c.primary).map(|c| c.id.clone());
                    Some((stored.account.clone(), primary))
                })
                .collect()
        };
        let kept = self.calendar.rounds.accounts.lock().unwrap();
        let mut events = Vec::new();
        for (name, primary) in signed_in {
            let key = name.to_lowercase();
            let Some(account) = kept.get(&key) else {
                continue;
            };
            for (id, read) in &account.calendars {
                let primary = primary.as_ref() == Some(id);
                if (now - read.at <= TRUSTED) != trusted
                    || !accounts::calendar_is_on(&settings, &name, id, primary)
                {
                    continue;
                }
                events.extend(
                    read.events
                        .iter()
                        .map(|e| (key.clone(), id.clone(), e.clone())),
                );
            }
        }
        events
    }

    pub(super) fn calendar_meetings(&self) -> Meetings {
        let calendar = self.settings().calendar;
        let rules = MeetingRules {
            without_guests: calendar.without_guests,
            focus_time: calendar.focus_time,
        };
        let events = self.calendar_events(true).into_iter().map(|(_, _, e)| e);
        Meetings {
            meetings: reading::meetings(events, &rules),
            rules,
        }
    }

    /// Hands the running meeting to the hold, says the word before and tells the apps of a
    /// change. Works only from what is in memory.
    fn calendar_evaluate(&self) {
        let kept = &self.calendar.rounds;
        let _one = kept.evaluating.lock().unwrap_or_else(|e| e.into_inner());
        let now = self.now();
        let hold = self.settings().calendar.hold;
        let known = self.calendar_meetings();
        let running = reading::running(&known.meetings, now);
        let meeting = running.as_ref().filter(|_| hold).map(|r| MeetingHold {
            title: r.title.clone(),
            until: r.until,
            starts: r.starts,
        });
        // "No meeting" is only said on the strength of an answer, or to take back a meeting.
        // After a start the hold waits for that answer itself; a `None` before it would send
        // the summary in the middle of a meeting that is not known yet.
        let answered = self.calendar_answered();
        let (tell, was_holding) = {
            let mut run = kept.run.lock().unwrap();
            let was = std::mem::replace(&mut run.holding, meeting.is_some());
            let tell = meeting.is_some() || run.gave || (run.first_done && answered);
            run.gave |= meeting.is_some();
            (tell, was)
        };
        if tell {
            self.hold_set_meeting(meeting);
        }
        // After the hold ended, so that the notice is not held.
        if was_holding && hold && running.is_none() {
            self.calendar_say_old(&known.rules, now);
        }
        self.calendar_word_before(&known);
        self.calendar_announce();
    }

    /// Says once that a meeting holds no more because its calendar could not be read.
    fn calendar_say_old(&self, rules: &MeetingRules, now: DateTime<Utc>) {
        let mut old: HashMap<(String, String), Vec<CalendarEvent>> = HashMap::new();
        for (account, id, event) in self.calendar_events(false) {
            old.entry((account, id)).or_default().push(event);
        }
        let since = {
            let mut kept = self.calendar.rounds.accounts.lock().unwrap();
            let mut since: Option<DateTime<Utc>> = None;
            for ((account, id), events) in old {
                if reading::running(&reading::meetings(events, rules), now).is_none() {
                    continue;
                }
                let account = kept.get_mut(&account);
                let Some(read) = account.and_then(|a| a.calendars.get_mut(&id)) else {
                    continue;
                };
                if !std::mem::replace(&mut read.said_old, true) {
                    since = Some(since.map_or(read.at, |since| since.min(read.at)));
                }
            }
            since
        };
        let Some(since) = since else {
            return;
        };
        let since = since.with_timezone(&chrono::Local).format("%H:%M");
        self.bus.publish(&Event::Notice {
            kind: NoticeKind::ConnectorRefused,
            title: "The calendar could not be read".into(),
            body: format!(
                "The calendar could not be read since {since}. Notifications are not held."
            ),
            session_id: None,
            connector: Some("calendar".into()),
            question_id: None,
        });
    }
}
