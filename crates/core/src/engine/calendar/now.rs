//! `calendar.now`: the row above the Inbox, and the word before a meeting.

use super::*;
use chrono::TimeDelta;
use std::collections::HashSet;
use switchyard_intake::calendar as reading;
use switchyard_proto::{CalendarNow, MeetingNow, NextMeeting, NoticeKind, SessionState};

/// The next meeting is on the row when it starts within this.
const SOON: TimeDelta = TimeDelta::hours(2);
const MOST_NAMED: usize = 3;

#[derive(Default)]
pub(crate) struct Kept {
    /// The meetings whose word before was said, by `uid` and start.
    told: Mutex<HashSet<(String, DateTime<Utc>)>>,
    /// What the apps were last told.
    shown: Mutex<Option<String>>,
}

/// Whole minutes, a started one counted.
fn minutes(of: TimeDelta) -> i64 {
    (of.num_milliseconds() + 59_999) / 60_000
}

impl Engine {
    pub(crate) fn calendar_now(&self) -> CalendarNow {
        let now = self.now();
        let meetings = self.calendar_meetings().meetings;
        let next = reading::next_after(&meetings, now).filter(|next| next.start - now <= SOON);
        CalendarNow {
            free_minutes: next.map(|next| minutes(next.start - now) as u32),
            next: next.map(|next| NextMeeting {
                title: next.title.clone(),
                start: next.start,
                end: next.end,
                join_url: next.join_url.clone(),
                url: next.url.clone(),
            }),
            meeting: reading::running(&meetings, now).map(|running| MeetingNow {
                title: running.title,
                until: running.until,
            }),
            problem: self.calendar_problem(),
        }
    }

    /// Each account that cannot be read, as a sentence.
    fn calendar_problem(&self) -> Option<String> {
        let file = accounts::CalendarFile::load(&self.cfg.data_dir);
        let seen = self.calendar.seen.lock().unwrap();
        let sentences: Vec<String> = file
            .accounts
            .iter()
            .filter_map(|stored| {
                let known = seen.accounts.get(&stored.account);
                let (state, problem) = accounts::account_state(stored, known);
                let problem = problem.unwrap_or_default();
                let name = &stored.account;
                let what = match state {
                    ConnectorState::Refused if !problem.contains("administrator") => {
                        format!("{name} must sign in again.")
                    }
                    ConnectorState::Unreachable if problem == rounds::UNREACHABLE => {
                        format!("{name} cannot be read.")
                    }
                    ConnectorState::Refused | ConnectorState::Unreachable => {
                        format!("{name}: {problem}")
                    }
                    _ => return None,
                };
                Some(format!("{what} Its meetings hold nothing."))
            })
            .collect();
        Some(sentences.join(" ")).filter(|s| !s.is_empty())
    }

    /// Before a meeting, when agents wait: once for each meeting.
    pub(super) fn calendar_word_before(&self, known: &rounds::Meetings) {
        let before = self.settings().calendar.before_minutes;
        let now = self.now();
        let mut told = self.calendar.now.told.lock().unwrap();
        told.retain(|(_, start)| *start >= now);
        let Some(next) = reading::next_after(&known.meetings, now) else {
            return;
        };
        let lead = next.start - now;
        let key = (next.uid.clone(), next.start);
        if before == 0 || lead > TimeDelta::minutes(before.into()) || told.contains(&key) {
            return;
        }
        // Said after the hold, or after its wait at a start, with the minutes that are left then.
        // And only to somebody: what nobody hears is not told.
        if self.hold_get().on || self.bus.subscriber_count() == 0 {
            return;
        }
        let Ok(sessions) = self.store.list_sessions() else {
            return;
        };
        let waiting: Vec<&str> = sessions
            .iter()
            .filter(|s| s.state == SessionState::WaitingOnMe)
            .map(|s| s.name.as_str())
            .collect();
        // Not told yet: one that begins to wait before the meeting is still said.
        if waiting.is_empty() {
            return;
        }
        told.insert(key);
        drop(told);
        let until = reading::running(&known.meetings, next.start).map_or(next.end, |r| r.until);
        let until = until.with_timezone(&chrono::Local).format("%H:%M");
        let count = match waiting.len() {
            1 => "1 agent waits for you".to_string(),
            n => format!("{n} agents wait for you"),
        };
        let names = waiting[..waiting.len().min(MOST_NAMED)].join(", ");
        let unit = match minutes(lead) {
            1 => "1 minute".to_string(),
            n => format!("{n} minutes"),
        };
        self.bus.publish(&Event::Notice {
            kind: NoticeKind::MeetingSoon,
            title: format!("{} in {unit}", next.title),
            body: format!("{count}: {names}. They wait until {until}."),
            session_id: None,
            connector: None,
            question_id: None,
        });
    }

    /// `calendar_changed` when an account or the row differs from what the apps were last told.
    /// Minutes that passed are no change: the apps count them.
    pub(super) fn calendar_announce(&self) {
        let mut row = self.calendar_now();
        row.free_minutes = None;
        let file = accounts::CalendarFile::load(&self.cfg.data_dir);
        let accounts: Vec<_> = {
            let seen = self.calendar.seen.lock().unwrap();
            file.accounts
                .iter()
                .map(|stored| {
                    let known = seen.accounts.get(&stored.account);
                    let calendars: Vec<_> = known
                        .iter()
                        .flat_map(|k| &k.calendars)
                        .map(|c| (&c.id, &c.name, c.primary))
                        .collect();
                    let state = accounts::account_state(stored, known);
                    serde_json::json!([stored.account, state.0, state.1, calendars])
                })
                .collect()
        };
        let shown = serde_json::json!([accounts, row]).to_string();
        let nothing = serde_json::json!([[], CalendarNow::default()]).to_string();
        let changed = {
            let mut last = self.calendar.now.shown.lock().unwrap();
            let changed = last.as_ref().unwrap_or(&nothing) != &shown;
            *last = Some(shown);
            changed
        };
        if changed {
            self.calendar_changed();
        }
    }
}
