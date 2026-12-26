//! The loop that asks Google and hands the running meeting to the hold.
//!
//! The tick and the asking are apart: a tick only works from what is in memory, so a slow or
//! failing account delays neither it nor the end of a hold.

use super::super::MeetingHold;
use super::*;
use chrono::TimeDelta;
use std::collections::{HashMap, HashSet};
use std::time::Duration;
use switchyard_intake::calendar::{self as reading, CalendarEvent, GoogleError, MeetingRules};
use switchyard_intake::HttpRequest;
use switchyard_proto::NoticeKind;
use tokio::sync::watch;
use tokio::time::Instant;

const TICK: Duration = Duration::from_secs(30);
const EVERY: TimeDelta = TimeDelta::minutes(5);
/// A tick further than this from the one before it follows a sleep or a new time.
const JUMP: TimeDelta = TimeDelta::minutes(2);
const LIST_EVERY: TimeDelta = TimeDelta::hours(1);
/// An answer older than this holds nothing.
const TRUSTED: TimeDelta = TimeDelta::minutes(60);
/// An answer from further ahead than this is not trusted: the clock was set back.
const EARLY: TimeDelta = TimeDelta::minutes(2);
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
    /// The accounts that are asked now, by name in small letters.
    flying: HashSet<String>,
    /// Those of them that were asked for again meanwhile.
    again: HashSet<String>,
    started: Option<DateTime<Utc>>,
    ticked: Option<DateTime<Utc>>,
    /// How often a round was asked for.
    asks: u64,
    /// No account was still being asked once since Core started.
    first_done: bool,
    /// The meeting of the last evaluation was held.
    holding: bool,
    /// The hold was given a meeting since Core started.
    gave: bool,
}

#[derive(Default)]
struct Account {
    /// Which login all of this belongs to.
    login: Option<DateTime<Utc>>,
    listed_at: Option<DateTime<Utc>>,
    failed: u32,
    /// What was last read of each calendar, by its id.
    calendars: HashMap<String, Read>,
}

impl Account {
    /// A new login starts over: its failures are not the old one's.
    fn of_login(&mut self, login: DateTime<Utc>) {
        if self.login != Some(login) {
            self.login = Some(login);
            self.listed_at = None;
            self.failed = 0;
        }
    }
}

struct Read {
    events: Vec<CalendarEvent>,
    /// When the asking began.
    at: DateTime<Utc>,
    primary: bool,
    old: Old,
}

/// Whether the owner has to hear that this answer holds no more for its age.
#[derive(PartialEq, Eq)]
enum Old {
    No,
    /// A hold ended for it; said if the next round brings no new answer.
    ToSay,
    Said,
}

/// An account that is being asked. Dropped before it landed, when Core stops, it is freed.
struct Flight {
    engine: Arc<Engine>,
    key: String,
    landed: bool,
}

impl Drop for Flight {
    fn drop(&mut self) {
        if self.landed {
            return;
        }
        let kept = &self.engine.calendar.rounds;
        let mut run = kept.run.lock().unwrap_or_else(|e| e.into_inner());
        run.flying.remove(&self.key);
        run.again.remove(&self.key);
        kept.busy.send_replace(!run.flying.is_empty());
    }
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

async fn stopped(mut stop: watch::Receiver<bool>) {
    let _ = stop.wait_for(|stop| *stop).await;
}

pub(crate) async fn calendar_loop(engine: Arc<Engine>) {
    // For tests that count what is asked of Google.
    if engine.cfg.calendar_round_every == Some(Duration::MAX) {
        return;
    }
    let stop = stopped(engine.stop.subscribe());
    tokio::pin!(stop);
    let mut every = tokio::time::interval(TICK);
    every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            _ = every.tick() => engine.calendar_tick(),
            _ = engine.calendar.wanted.notified() => engine.calendar_start_round(),
            _ = &mut stop => return,
        }
    }
}

impl Engine {
    /// Ends and begins the holds from what is known, and asks Google when it is time.
    pub fn calendar_tick(&self) {
        let has_client = self
            .calendar_file()
            .is_ok_and(|file| !file.client_id.is_empty());
        if !has_client {
            // A meeting that the loop still holds for a client that is gone ends here.
            let holding = self.calendar.rounds.run.lock().unwrap().holding;
            if holding {
                self.calendar_evaluate();
            }
            return;
        }
        let every = self.cfg.calendar_round_every;
        let every = every.and_then(|every| TimeDelta::from_std(every).ok());
        let due = {
            let now = self.now();
            let mut run = self.calendar.rounds.run.lock().unwrap();
            let jumped = run.ticked.is_some_and(|last| (now - last).abs() > JUMP);
            run.ticked = Some(now);
            jumped
                || run
                    .started
                    .is_none_or(|at| now - at >= every.unwrap_or(EVERY))
        };
        if due {
            self.calendar_start_round();
        } else {
            self.calendar_evaluate();
        }
    }

    /// Waits until no account is being asked.
    pub async fn calendar_settle(&self) {
        let mut busy = self.calendar.rounds.busy.subscribe();
        let _ = busy.wait_for(|busy| !busy).await;
    }

    /// How often a round was asked for, so that a test can wait for the next.
    pub fn calendar_asks(&self) -> u64 {
        self.calendar.rounds.run.lock().unwrap().asks
    }

    /// The accounts that do not have to sign in again.
    fn calendar_to_ask(&self) -> Vec<String> {
        let file = self.calendar_file().unwrap_or_default();
        let seen = self.calendar.seen.lock().unwrap();
        file.accounts
            .iter()
            .filter(|stored| {
                let known = seen.accounts.get(&stored.account);
                accounts::account_state(stored, known).0 != ConnectorState::Refused
            })
            .map(|stored| stored.account.clone())
            .collect()
    }

    /// A round now. Each account by itself: one that is still asked is asked once more after,
    /// and delays no other.
    fn calendar_start_round(&self) {
        // A switch or a removed account counts at once.
        self.calendar_evaluate();
        let asked = self.calendar_to_ask();
        let kept = &self.calendar.rounds;
        let idle = {
            let mut run = kept.run.lock().unwrap();
            run.started = Some(self.now());
            for account in asked {
                let key = account.to_lowercase();
                if !run.flying.insert(key.clone()) {
                    run.again.insert(key);
                    continue;
                }
                let engine = self.arc();
                let stop = self.stop.subscribe();
                tokio::spawn(async move {
                    let mut flight = Flight {
                        engine: engine.clone(),
                        key,
                        landed: false,
                    };
                    tokio::select! {
                        _ = engine.calendar_account_rounds(account, &mut flight) => {}
                        _ = stopped(stop) => {}
                    }
                });
            }
            let idle = run.flying.is_empty();
            run.first_done |= idle;
            kept.busy.send_replace(!idle);
            run.asks += 1;
            idle
        };
        if idle {
            self.calendar_evaluate();
        }
    }

    async fn calendar_account_rounds(&self, account: String, flight: &mut Flight) {
        let kept = &self.calendar.rounds;
        loop {
            self.calendar_ask_account(account.clone()).await;
            self.calendar_say_old(&flight.key);
            let wanted = self.calendar_to_ask().contains(&account);
            let last = {
                let mut run = kept.run.lock().unwrap();
                if run.again.remove(&flight.key) && wanted {
                    continue;
                }
                run.flying.remove(&flight.key);
                flight.landed = true;
                let last = run.flying.is_empty();
                run.first_done |= last;
                last
            };
            if last {
                self.calendar_evaluate();
            }
            let run = kept.run.lock().unwrap();
            kept.busy.send_replace(!run.flying.is_empty());
            return;
        }
    }

    async fn calendar_ask_account(&self, account: String) {
        let login = self.calendar_login(&account);
        let mut asking = Asking {
            account,
            wait: Duration::from_secs(1),
            deadline: Instant::now() + PER_ACCOUNT,
        };
        let read = tokio::time::timeout_at(asking.deadline, self.calendar_read(&mut asking))
            .await
            .unwrap_or(Err(Stop::Failed));
        let account = asking.account;
        // What happened to a login that is over says nothing about the new one.
        if self.calendar_login(&account) == login {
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
        }
        self.calendar_evaluate();
    }

    fn calendar_failed_rounds(&self, account: &str, failed: bool) -> u32 {
        let Some(login) = self.calendar_login(account) else {
            return 0;
        };
        let mut kept = self.calendar.rounds.accounts.lock().unwrap();
        let entry = kept.entry(account.to_lowercase()).or_default();
        entry.of_login(login);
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
    /// Each is tried once before any is tried again.
    async fn calendar_read(&self, asking: &mut Asking) -> Result<(), Stop> {
        let account = asking.account.clone();
        let mut list_due = self.calendar_list_is_due(&account);
        let mut list_unreadable = false;
        let mut done = HashSet::new();
        let (mut read, mut unreadable) = (0, 0);
        loop {
            let mut failed = false;
            if list_due {
                match self.calendar_read_list(asking).await {
                    Ok(()) => list_due = false,
                    // The known list is used meanwhile.
                    Err(Stop::Failed) => failed = true,
                    Err(Stop::Unreadable) => {
                        list_due = false;
                        list_unreadable = true;
                    }
                    Err(stop) => return Err(stop),
                }
            }
            for (id, primary) in self.calendar_known(&account) {
                if !self.calendar_has(&account) {
                    return Ok(());
                }
                if done.contains(&id)
                    || !accounts::calendar_is_on(&self.settings(), &account, &id, primary)
                {
                    continue;
                }
                match self.calendar_read_events(asking, &id).await {
                    Ok((from, events)) => {
                        self.calendar_keep(&account, &id, primary, from, events);
                        self.calendar_evaluate();
                        read += 1;
                        done.insert(id);
                    }
                    Err(Stop::Unreadable) => {
                        unreadable += 1;
                        done.insert(id);
                    }
                    Err(Stop::Failed) => failed = true,
                    Err(stop) => return Err(stop),
                }
            }
            if !failed {
                break;
            }
            if Instant::now() + asking.wait >= asking.deadline {
                return Err(Stop::Failed);
            }
            tokio::time::sleep(asking.wait).await;
            asking.wait = (asking.wait * 2).min(LONGEST_WAIT);
        }
        if list_unreadable || (read == 0 && unreadable > 0) {
            return Err(Stop::Failed);
        }
        Ok(())
    }

    /// The calendars of the last list, the primary one first.
    fn calendar_known(&self, account: &str) -> Vec<(String, bool)> {
        let seen = self.calendar.seen.lock().unwrap();
        let known = seen.accounts.get(account);
        let calendars = known.into_iter().flat_map(|k| &k.calendars);
        let mut calendars: Vec<_> = calendars.map(|c| (c.id.clone(), c.primary)).collect();
        calendars.sort_by_key(|(_, primary)| !primary);
        calendars
    }

    fn calendar_keep(
        &self,
        account: &str,
        id: &str,
        primary: bool,
        from: DateTime<Utc>,
        events: Vec<CalendarEvent>,
    ) {
        // By the file: what was seen may still name an account that is gone. What is put in
        // after a removal all the same is forgotten by the next evaluation.
        let Some(login) = self.calendar_login(account) else {
            return;
        };
        if !accounts::calendar_is_on(&self.settings(), account, id, primary) {
            return;
        }
        let read = Read {
            events,
            at: from,
            primary,
            old: Old::No,
        };
        let mut kept = self.calendar.rounds.accounts.lock().unwrap();
        let entry = kept.entry(account.to_lowercase()).or_default();
        entry.of_login(login);
        entry.calendars.insert(id.to_string(), read);
    }

    fn calendar_list_is_due(&self, account: &str) -> bool {
        let listed_at = {
            let kept = self.calendar.rounds.accounts.lock().unwrap();
            kept.get(&account.to_lowercase()).and_then(|e| e.listed_at)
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
        if let Some(login) = login {
            entry.of_login(login);
        }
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
    ) -> Result<(DateTime<Utc>, Vec<CalendarEvent>), Stop> {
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
                return Ok((from, events));
            }
        }
        Err(Stop::Unreadable)
    }

    /// One question to the calendar. `Failed` is what may be asked again: Google limits or
    /// cannot answer.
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
            let token = match self.calendar_access_token(&asking.account).await {
                Ok(token) => token,
                Err(CalendarError::Limited | CalendarError::Unreachable(_)) => {
                    return Err(Stop::Failed)
                }
                // Noted by the accounts.
                Err(_) => return Err(Stop::Noted),
            };
            let bearer = format!("Bearer {}", token.expose());
            let sent = request.clone().header("Authorization", bearer);
            // No answer is as a server that is down.
            let Ok(response) = self.http.send(sent).await else {
                return Err(Stop::Failed);
            };
            let body = String::from_utf8_lossy(&response.body);
            if (200..300).contains(&response.status) {
                self.calendar.seen.lock().unwrap().checked_at = Some(self.now());
                return Ok(body.into_owned());
            }
            return Err(match reading::google_error(response.status, &body) {
                GoogleError::Expired if !asked_anew => {
                    asked_anew = true;
                    self.calendar_forget_token(&asking.account);
                    continue;
                }
                GoogleError::Expired => {
                    let why = LoginEnd::Expired;
                    self.calendar_login_ended(&asking.account, login, why).await;
                    Stop::Noted
                }
                GoogleError::Blocked(said) => {
                    let why = LoginEnd::Blocked(oauth::sentence(&said, &[&token]));
                    self.calendar_login_ended(&asking.account, login, why).await;
                    Stop::Noted
                }
                GoogleError::NotEnabled => Stop::NotEnabled,
                GoogleError::Limited => Stop::Failed,
                GoogleError::Other(status) if status >= 500 => Stop::Failed,
                GoogleError::Other(_) => Stop::Unreadable,
            });
        }
    }

    /// Whether a calendar was read since Core started. Without one the hold is left alone.
    fn calendar_answered(&self) -> bool {
        let kept = self.calendar.rounds.accounts.lock().unwrap();
        kept.values().any(|account| !account.calendars.is_empty())
    }

    /// Forgets, with their titles, links and failures, the accounts that are not in the file
    /// and the calendars that are off.
    fn calendar_forget_gone(&self) {
        let settings = self.settings();
        // Without the file nothing was read either, so nothing is forgotten.
        let Ok(file) = self.calendar_file() else {
            return;
        };
        let mut kept = self.calendar.rounds.accounts.lock().unwrap();
        kept.retain(|name, account| {
            let mut stored = file.accounts.iter();
            let Some(stored) = stored.find(|a| a.account.to_lowercase() == *name) else {
                return false;
            };
            account.of_login(stored.since);
            account.calendars.retain(|id, read| {
                accounts::calendar_is_on(&settings, &stored.account, id, read.primary)
            });
            true
        });
    }

    /// Whether an answer of this age may hold.
    fn calendar_trusts(at: DateTime<Utc>, now: DateTime<Utc>) -> bool {
        now - at <= TRUSTED && at - now <= EARLY
    }

    /// The events of the calendars that are on, of the accounts that are signed in. With
    /// `trusted` those of the answers that are young enough, else of the others.
    fn calendar_events(&self, trusted: bool) -> Vec<(String, String, CalendarEvent)> {
        let now = self.now();
        let signed_in: Vec<String> = self.calendar_to_ask();
        let kept = self.calendar.rounds.accounts.lock().unwrap();
        let mut events = Vec::new();
        for name in signed_in {
            let key = name.to_lowercase();
            let Some(account) = kept.get(&key) else {
                continue;
            };
            for (id, read) in &account.calendars {
                if Self::calendar_trusts(read.at, now) != trusted {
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
        self.calendar_forget_gone();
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
        if was_holding && hold && running.is_none() {
            self.calendar_mark_old(&known.rules, now);
        }
        self.calendar_word_before(&known);
        self.calendar_announce();
    }

    /// Notes the answers for whose age a meeting holds no more.
    fn calendar_mark_old(&self, rules: &MeetingRules, now: DateTime<Utc>) {
        let mut old: HashMap<(String, String), Vec<CalendarEvent>> = HashMap::new();
        for (account, id, event) in self.calendar_events(false) {
            old.entry((account, id)).or_default().push(event);
        }
        let mut kept = self.calendar.rounds.accounts.lock().unwrap();
        for ((account, id), events) in old {
            if reading::running(&reading::meetings(events, rules), now).is_none() {
                continue;
            }
            let account = kept.get_mut(&account);
            let read = account.and_then(|a| a.calendars.get_mut(&id));
            if let Some(read) = read.filter(|read| read.old == Old::No) {
                read.old = Old::ToSay;
            }
        }
    }

    /// Says once, after the round of `landed` brought no new answer, that a meeting holds no
    /// more because its calendar could not be read. Waits for the other accounts that have to
    /// say the same and are still asked, so that there is one notice.
    fn calendar_say_old(&self, landed: &str) {
        let flying = self.calendar.rounds.run.lock().unwrap().flying.clone();
        let since = {
            let mut kept = self.calendar.rounds.accounts.lock().unwrap();
            let to_say = |a: &Account| a.calendars.values().any(|r| r.old == Old::ToSay);
            if kept
                .iter()
                .any(|(name, a)| name != landed && flying.contains(name) && to_say(a))
            {
                return;
            }
            let reads = kept.values_mut().flat_map(|a| a.calendars.values_mut());
            let mut since: Option<DateTime<Utc>> = None;
            for read in reads.filter(|read| read.old == Old::ToSay) {
                read.old = Old::Said;
                since = Some(since.map_or(read.at, |since| since.min(read.at)));
            }
            since
        };
        let Some(since) = since.filter(|_| self.settings().calendar.hold) else {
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

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use serde_json::json;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use switchyard_intake::{HttpClient, HttpResponse, IntakeError};
    use switchyard_proto::RemoveAccountParams;
    use switchyard_secrets::{
        KeychainBackend, KeychainError, Platform, Secret, SystemRunner, CALENDAR_CLIENT_KEY,
    };

    const DANA: &str = "dana@example.com";

    /// Every entry is there and is the same made-up text.
    struct Keys;
    impl KeychainBackend for Keys {
        fn get(&self, _: &str, _: &str) -> Result<Option<Secret>, KeychainError> {
            Ok(Some(Secret::new("marker".into())))
        }
        fn exists(&self, _: &str, _: &str) -> Result<bool, KeychainError> {
            Ok(true)
        }
        fn set(&self, _: &str, _: &str, _: &Secret) -> Result<(), KeychainError> {
            Ok(())
        }
        fn delete(&self, _: &str, _: &str) -> Result<(), KeychainError> {
            Ok(())
        }
    }

    /// Google, which keeps the events back while `held`.
    #[derive(Default)]
    struct Net {
        held: watch::Sender<bool>,
        waiting: AtomicUsize,
        answered: AtomicBool,
    }

    #[async_trait]
    impl HttpClient for Net {
        async fn send(&self, request: HttpRequest) -> Result<HttpResponse, IntakeError> {
            let body = if request.url.ends_with("/token") {
                json!({"access_token": "a", "expires_in": 3599})
            } else if request.url.contains("calendarList") {
                json!({"items": [{"id": DANA, "summary": DANA, "primary": true}]})
            } else {
                let mut held = self.held.subscribe();
                self.waiting.fetch_add(1, Ordering::SeqCst);
                let _ = held.wait_for(|held| !held).await;
                self.answered.store(true, Ordering::SeqCst);
                let at = |minutes| (Utc::now() + TimeDelta::minutes(minutes)).to_rfc3339();
                json!({"items": [{"iCalUID": "a", "summary": "Sprint review",
                    "start": {"dateTime": at(-1)}, "end": {"dateTime": at(30)},
                    "hangoutLink": "https://meet.google.com/abc-defg-hij"}]})
            };
            Ok(HttpResponse::json(200, &body))
        }
    }

    #[tokio::test]
    async fn an_account_removed_while_its_events_are_asked_leaves_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let mut cfg = CoreConfig::from_env().unwrap();
        cfg.home = dir.path().join("home");
        cfg.data_dir = dir.path().join("data");
        cfg.aws_config_file = dir.path().join("home/.aws/config");
        cfg.google = Default::default();
        std::fs::create_dir_all(&cfg.data_dir).unwrap();
        let file = json!({"client_id": "x.apps.googleusercontent.com",
            "accounts": [{"account": DANA, "since": "2026-12-01T00:00:00Z"}]});
        std::fs::write(cfg.data_dir.join("calendar.json"), file.to_string()).unwrap();
        let broker = Broker::new(Arc::new(SystemRunner))
            .with_platform(Platform::MacOs)
            .with_keychain(Arc::new(Keys));
        assert!(broker.calendar_secret(CALENDAR_CLIENT_KEY).is_ok());
        let net = Arc::new(Net::default());
        let engine = Engine::new(
            cfg,
            Arc::new(Store::open_in_memory().unwrap()),
            Arc::new(broker),
            net.clone(),
            EventBus::new(),
        );
        let kept = |engine: &Engine| engine.calendar.rounds.accounts.lock().unwrap().len();

        engine.calendar_tick();
        engine.calendar_settle().await;
        assert!(engine.calendar_now().meeting.is_some(), "it was read");
        assert_eq!(kept(&engine), 1);

        net.held.send_replace(true);
        net.answered.store(false, Ordering::SeqCst);
        engine
            .cfg
            .clock_ahead
            .fetch_add(301, std::sync::atomic::Ordering::SeqCst);
        engine.calendar_tick();
        while net.waiting.load(Ordering::SeqCst) < 2 {
            tokio::task::yield_now().await;
        }
        let params = RemoveAccountParams {
            account: DANA.into(),
        };
        engine.calendar_remove_account(params).await.unwrap();
        net.held.send_replace(false);
        engine.calendar_settle().await;
        assert!(net.answered.load(Ordering::SeqCst));
        assert_eq!(kept(&engine), 0);
        assert_eq!(engine.calendar_now(), Default::default());
    }
}
