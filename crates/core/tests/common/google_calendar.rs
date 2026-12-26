//! A stand-in of Google's calendar API for `FakeHttp`: the calendars and events of each account,
//! in pages, a switch for each kind of failure and every request that came.
//!
//! It goes behind the token address of [`super::google`], which says whose access token a
//! request carries: give [`GoogleCalendar::answer`] to `rig_with` and then [`GoogleCalendar::of`]
//! the `Google` of that rig.
#![allow(dead_code)]

use super::google::Google;
use chrono::{DateTime, Utc};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use switchyard_intake::{HttpRequest, HttpResponse};
use tokio::time::Instant;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    /// 429.
    TooMany,
    /// 403 of the domain `usageLimits`.
    UsageLimits,
    /// 503.
    Down,
    /// 401.
    Unauthorized,
    /// 403, the API is not switched on.
    NotEnabled,
    /// 403, an administrator's policy.
    Blocked,
    /// 404.
    NotFound,
}

pub const BLOCKED_SENTENCE: &str = "Access is restricted by your organisation.";

impl Failure {
    fn answer(self) -> HttpResponse {
        let reason = |status: u16, domain: &str, reason: &str, message: &str| {
            HttpResponse::json(
                status,
                &json!({"error": {"code": status, "message": message,
                    "errors": [{"domain": domain, "reason": reason}]}}),
            )
        };
        match self {
            Failure::TooMany => reason(429, "global", "rateLimitExceeded", "slow down"),
            Failure::UsageLimits => reason(403, "usageLimits", "rateLimitExceeded", "slow"),
            Failure::Down => reason(503, "global", "backendError", "down"),
            Failure::Unauthorized => reason(401, "global", "authError", "no"),
            Failure::NotEnabled => reason(403, "usageLimits", "accessNotConfigured", "off"),
            Failure::Blocked => reason(403, "global", "domainPolicy", BLOCKED_SENTENCE),
            Failure::NotFound => reason(404, "global", "notFound", "Not Found"),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Asked {
    pub account: String,
    /// `None`: the list of calendars.
    pub calendar: Option<String>,
    pub at: Instant,
}

/// Which requests a failure is for; `None` is any.
struct Failing {
    account: Option<String>,
    calendar: Option<String>,
    /// Only the list of calendars.
    list_only: bool,
    /// From this page on; the first is 0.
    page: usize,
    failure: Failure,
    /// How often; `None` until it is taken away.
    times: Option<usize>,
}

#[derive(Default)]
struct State {
    /// (id, name, primary) of each account.
    calendars: HashMap<String, Vec<(String, String, bool)>>,
    events: HashMap<(String, String), Vec<Value>>,
    failing: Vec<Failing>,
    page_size: Option<usize>,
    requests: Vec<Asked>,
}

#[derive(Default)]
pub struct GoogleCalendar {
    google: OnceLock<Arc<Google>>,
    state: Mutex<State>,
}

/// A meeting with a guest.
pub fn event(uid: &str, title: &str, start: DateTime<Utc>, end: DateTime<Utc>) -> Value {
    json!({"id": uid, "iCalUID": uid, "status": "confirmed", "summary": title,
        "start": {"dateTime": start.to_rfc3339()}, "end": {"dateTime": end.to_rfc3339()},
        "attendees": [{"self": true, "responseStatus": "accepted"}, {"responseStatus": "accepted"}],
        "hangoutLink": "https://meet.google.com/abc-defg-hij",
        "htmlLink": "https://www.google.com/calendar/event?eid=ZXhhbXBsZQ"})
}

impl GoogleCalendar {
    pub fn of(&self, google: Arc<Google>) {
        let _ = self.google.set(google);
    }

    /// The account's own calendar, named as the account, and no other so far.
    pub fn account(&self, account: &str) {
        let own = (account.to_string(), account.to_string(), true);
        let mut state = self.state.lock().unwrap();
        state.calendars.insert(account.into(), vec![own]);
    }

    /// A further calendar of the account.
    pub fn calendar(&self, account: &str, id: &str, name: &str) {
        let mut state = self.state.lock().unwrap();
        let list = state.calendars.entry(account.into()).or_default();
        list.push((id.into(), name.into(), false));
    }

    /// The list names the calendars the other way round, the primary one last.
    pub fn reverse(&self, account: &str) {
        let mut state = self.state.lock().unwrap();
        state.calendars.get_mut(account).unwrap().reverse();
    }

    pub fn put(&self, account: &str, calendar: &str, events: Vec<Value>) {
        let key = (account.to_string(), calendar.to_string());
        self.state.lock().unwrap().events.insert(key, events);
    }

    /// Events of one answer.
    pub fn page_size(&self, size: usize) {
        self.state.lock().unwrap().page_size = Some(size);
    }

    pub fn fail(&self, account: Option<&str>, calendar: Option<&str>, failure: Failure) {
        self.failing(account, calendar, 0, failure, None);
    }

    /// Only the next `times` requests.
    pub fn fail_times(&self, account: Option<&str>, failure: Failure, times: usize) {
        self.failing(account, None, 0, failure, Some(times));
    }

    /// Pages after the first one fail.
    pub fn fail_later_pages(&self, failure: Failure) {
        self.failing(None, None, 1, failure, None);
    }

    fn failing(
        &self,
        account: Option<&str>,
        calendar: Option<&str>,
        page: usize,
        failure: Failure,
        times: Option<usize>,
    ) {
        self.state.lock().unwrap().failing.push(Failing {
            list_only: false,
            account: account.map(str::to_string),
            calendar: calendar.map(str::to_string),
            page,
            failure,
            times,
        });
    }

    /// The list of calendars fails, the events do not.
    pub fn fail_list(&self, failure: Failure) {
        self.failing(None, None, 0, failure, None);
        let mut state = self.state.lock().unwrap();
        state.failing.last_mut().unwrap().list_only = true;
    }

    pub fn mend(&self) {
        self.state.lock().unwrap().failing.clear();
    }

    pub fn requests(&self) -> Vec<Asked> {
        self.state.lock().unwrap().requests.clone()
    }

    /// The `events.list` requests for one calendar of one account.
    pub fn asked(&self, account: &str, calendar: &str) -> usize {
        self.requests()
            .iter()
            .filter(|r| r.account == account && r.calendar.as_deref() == Some(calendar))
            .count()
    }

    pub fn lists(&self, account: &str) -> usize {
        self.requests()
            .iter()
            .filter(|r| r.account == account && r.calendar.is_none())
            .count()
    }

    /// `None` for a request that is not for the calendar.
    pub fn answer(&self, request: &HttpRequest) -> Option<HttpResponse> {
        let url = reqwest::Url::parse(&request.url).ok()?;
        let path = url.path().strip_prefix("/calendar/v3/")?.to_string();
        let google = self.google.get()?;
        let Some(account) = google.account_of(request) else {
            return Some(Failure::Unauthorized.answer());
        };
        let calendar = path
            .strip_prefix("calendars/")
            .and_then(|rest| rest.strip_suffix("/events"))
            .map(|id| id.replace("%40", "@"));
        let page: usize = url
            .query_pairs()
            .find(|(k, _)| k == "pageToken")
            .and_then(|(_, v)| v.parse().ok())
            .unwrap_or(0);
        let mut state = self.state.lock().unwrap();
        state.requests.push(Asked {
            account: account.clone(),
            calendar: calendar.clone(),
            at: Instant::now(),
        });
        let failing = state.failing.iter_mut().find(|f| {
            f.account.as_ref().is_none_or(|a| *a == account)
                && f.calendar
                    .as_ref()
                    .is_none_or(|c| Some(c) == calendar.as_ref())
                && page >= f.page
                && !(f.list_only && calendar.is_some())
                && f.times != Some(0)
        });
        if let Some(failing) = failing {
            if let Some(times) = &mut failing.times {
                *times -= 1;
            }
            return Some(failing.failure.answer());
        }
        let items: Vec<Value> = match &calendar {
            None => state
                .calendars
                .get(&account)
                .into_iter()
                .flatten()
                .map(|(id, name, primary)| json!({"id": id, "summary": name, "primary": primary}))
                .collect(),
            Some(id) => {
                let key = (account.clone(), id.clone());
                state.events.get(&key).cloned().unwrap_or_default()
            }
        };
        let size = state.page_size.unwrap_or(usize::MAX);
        let shown: Vec<Value> = items
            .iter()
            .skip(page.saturating_mul(size))
            .take(size)
            .cloned()
            .collect();
        let mut body = json!({"items": shown});
        if (page + 1).saturating_mul(size) < items.len() {
            body["nextPageToken"] = json!((page + 1).to_string());
        }
        Some(HttpResponse::json(200, &body))
    }
}
