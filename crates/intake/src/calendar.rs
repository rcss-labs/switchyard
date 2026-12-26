//! Reads Google's calendar answers and decides what a meeting is. Asks nothing by itself.
//!
//! Titles and links of events are strangers' text: the `Debug` of a type here shows none.

use std::fmt;

use chrono::{DateTime, Duration, SecondsFormat, Utc};
use reqwest::Url;
use serde_json::Value;

use crate::error::IntakeError;
use crate::http::{percent_encode, HttpRequest};

const SERVICE: &str = "Google Calendar";
const LONGEST_TITLE: usize = 80;
/// Of a block; long, so that who shows it can take out what was sent before cutting it short.
const LONGEST_SENTENCE: usize = 2000;
const LONGEST_UID: usize = 1024;
const LONGEST_LINK: usize = 2000;
const NO_TITLE: &str = "(No title)";
const LONGEST_MEETING: Duration = Duration::hours(4);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page<T> {
    pub items: Vec<T>,
    /// The token of the next page; absent when this was the last one.
    pub next: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GoogleCalendar {
    pub id: String,
    pub name: String,
    pub primary: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventKind {
    Default,
    FocusTime,
    Other,
}

/// What the owner answered; `NotAsked` when the owner is not among the guests.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OwnAnswer {
    Accepted,
    Tentative,
    NeedsAction,
    Declined,
    NotAsked,
}

#[derive(Clone, PartialEq, Eq)]
pub struct CalendarEvent {
    /// `iCalUID`, else the event's id, cut to 1,024 characters; empty when it has neither.
    pub uid: String,
    pub title: String,
    pub start: DateTime<Utc>,
    pub end: DateTime<Utc>,
    pub kind: EventKind,
    pub busy: bool,
    pub answer: OwnAnswer,
    /// Somebody besides the owner is invited.
    pub guests: bool,
    pub join_url: Option<String>,
    pub url: Option<String>,
}

impl fmt::Debug for CalendarEvent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CalendarEvent")
            .field("start", &self.start)
            .field("end", &self.end)
            .field("kind", &self.kind)
            .field("busy", &self.busy)
            .field("answer", &self.answer)
            .field("guests", &self.guests)
            .field("call_link", &self.join_url.is_some())
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MeetingRules {
    pub without_guests: bool,
    pub focus_time: bool,
}

/// The chain of meetings that holds a moment: `starts` is the latest start among those that
/// run at it, so that meetings that have ended change nothing; `until` is the chain's end.
#[derive(Clone, PartialEq, Eq)]
pub struct Running {
    pub title: String,
    pub starts: DateTime<Utc>,
    pub until: DateTime<Utc>,
}

impl fmt::Debug for Running {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Running")
            .field("starts", &self.starts)
            .field("until", &self.until)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GoogleError {
    Expired,
    Limited,
    /// The Calendar API is not switched on in the owner's project.
    NotEnabled,
    /// An administrator's policy, with Google's sentence.
    Blocked(String),
    Other(u16),
}

/// What `calendar_list` reads and no more, so that no more of the owner's data comes here.
const LIST_FIELDS: &str = "nextPageToken,items(id,summary,summaryOverride,primary,deleted,hidden)";
/// The same for `events`.
const EVENT_FIELDS: &str = "nextPageToken,items(id,iCalUID,status,summary,start/dateTime,\
    end/dateTime,eventType,transparency,attendeesOmitted,\
    attendees(self,responseStatus,resource),organizer(self,email),hangoutLink,htmlLink,\
    conferenceData/entryPoints(entryPointType,uri))";

pub fn calendar_list_request(api: &str, page: Option<&str>) -> HttpRequest {
    let url = format!(
        "{api}/users/me/calendarList?maxResults=100&fields={}",
        percent_encode(LIST_FIELDS)
    );
    paged(url, page)
}

/// The events that end after `from` and start before `to`, each occurrence of a repeated one
/// by itself. The caller adds `Authorization`.
pub fn events_request(
    api: &str,
    calendar_id: &str,
    from: DateTime<Utc>,
    to: DateTime<Utc>,
    page: Option<&str>,
) -> HttpRequest {
    let time = |at: DateTime<Utc>| percent_encode(&at.to_rfc3339_opts(SecondsFormat::Secs, true));
    let url = format!(
        "{api}/calendars/{}/events?singleEvents=true&orderBy=startTime&maxResults=250\
         &timeMin={}&timeMax={}&fields={}",
        percent_encode(calendar_id),
        time(from),
        time(to),
        percent_encode(EVENT_FIELDS)
    );
    paged(url, page)
}

fn paged(mut url: String, page: Option<&str>) -> HttpRequest {
    if let Some(token) = page {
        url.push_str("&pageToken=");
        url.push_str(&percent_encode(token));
    }
    HttpRequest::get(url)
}

pub fn calendar_list(json: &str) -> Result<Page<GoogleCalendar>, IntakeError> {
    page(json, calendar)
}

/// All-day and cancelled events are left out, and so is one without a time that can be read
/// or whose end is not after its start.
pub fn events(json: &str) -> Result<Page<CalendarEvent>, IntakeError> {
    page(json, event)
}

/// An item that cannot be read is left out alone; a page that cannot is an error, since what
/// was not read whole counts as not read.
fn page<T>(json: &str, read: fn(&Value) -> Option<T>) -> Result<Page<T>, IntakeError> {
    let not_an_answer = || IntakeError::BadResponse {
        service: SERVICE,
        message: "not an answer of the calendar".into(),
    };
    // The parser's own message is not passed on: it may quote the answer.
    let answer: Value = serde_json::from_str(json).map_err(|_| not_an_answer())?;
    let answer = answer.as_object().ok_or_else(not_an_answer)?;
    let items = match answer.get("items") {
        None => &[][..],
        Some(items) => items.as_array().ok_or_else(not_an_answer)?,
    };
    let next = match answer.get("nextPageToken") {
        None => None,
        Some(token) => Some(token.as_str().ok_or_else(not_an_answer)?.to_string()),
    };
    Ok(Page {
        items: items.iter().filter_map(read).collect(),
        next,
    })
}

fn calendar(entry: &Value) -> Option<GoogleCalendar> {
    if entry["deleted"] == true || entry["hidden"] == true {
        return None;
    }
    // "." and ".." would be read as steps in the path of `events_request`, however written.
    let id = entry["id"]
        .as_str()
        .filter(|id| !matches!(*id, "" | "." | ".."))?;
    let name = ["summaryOverride", "summary"]
        .iter()
        .filter_map(|field| entry[*field].as_str())
        .map(|name| plain(name, LONGEST_TITLE))
        .find(|name| !name.is_empty());
    Some(GoogleCalendar {
        id: id.to_string(),
        name: name.unwrap_or_else(|| id.to_string()),
        primary: entry["primary"] == true,
    })
}

fn event(event: &Value) -> Option<CalendarEvent> {
    if event["status"] == "cancelled" {
        return None;
    }
    // An all-day event has a `date` and no `dateTime`.
    let time = |field: &str| {
        let text = event[field]["dateTime"].as_str()?;
        Some(DateTime::parse_from_rfc3339(text).ok()?.with_timezone(&Utc))
    };
    let (start, end) = (time("start")?, time("end")?);
    if end <= start {
        return None;
    }
    let title = plain(event["summary"].as_str().unwrap_or(""), LONGEST_TITLE);
    let attendees = event["attendees"].as_array().map_or(&[][..], Vec::as_slice);
    let own = attendees.iter().find(|guest| guest["self"] == true);
    let answer = own.map_or(OwnAnswer::NotAsked, |own| {
        match own["responseStatus"].as_str() {
            Some("accepted") => OwnAnswer::Accepted,
            Some("tentative") => OwnAnswer::Tentative,
            Some("declined") => OwnAnswer::Declined,
            _ => OwnAnswer::NeedsAction,
        }
    });
    // A booked room is nobody. A list that Google left out names guests all the same, and so
    // does an invitation from somebody else who is not in the list.
    let organizer = &event["organizer"];
    let invited = own.is_some()
        && organizer["self"] != true
        && organizer["email"].as_str().is_some_and(|e| !e.is_empty());
    let guests = invited
        || event["attendeesOmitted"] == true
        || attendees
            .iter()
            .any(|g| g.is_object() && g["self"] != true && g["resource"] != true);
    Some(CalendarEvent {
        uid: event["iCalUID"]
            .as_str()
            .or_else(|| event["id"].as_str())
            .unwrap_or("")
            .chars()
            .take(LONGEST_UID)
            .collect(),
        title: if title.is_empty() {
            NO_TITLE.into()
        } else {
            title
        },
        start,
        end,
        kind: match &event["eventType"] {
            Value::Null => EventKind::Default,
            kind => match kind.as_str() {
                Some("default") => EventKind::Default,
                Some("focusTime") => EventKind::FocusTime,
                _ => EventKind::Other,
            },
        },
        busy: event["transparency"] != "transparent",
        answer,
        guests,
        join_url: join_url(event),
        url: event["htmlLink"]
            .as_str()
            .and_then(link)
            .filter(|url| url.host_str().is_some_and(is_google))
            .map(String::from),
    })
}

/// Only from the fields that Google fills for a call: never from a place or a text.
fn join_url(event: &Value) -> Option<String> {
    let video = event["conferenceData"]["entryPoints"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|entry| entry["entryPointType"] == "video")
        .filter_map(|entry| entry["uri"].as_str());
    event["hangoutLink"]
        .as_str()
        .into_iter()
        .chain(video)
        .find_map(link)
        .map(String::from)
}

/// The address as parsed, so that what is opened is what was checked.
fn link(text: &str) -> Option<Url> {
    Url::parse(text).ok().filter(|url| {
        url.scheme() == "https"
            && url.host_str().is_some()
            && url.username().is_empty()
            && url.password().is_none()
            && url.as_str().len() <= LONGEST_LINK
    })
}

fn is_google(host: &str) -> bool {
    host == "google.com" || host.ends_with(".google.com")
}

/// One plain line of a stranger's text, cut: no control characters, nothing that is unseen or
/// turns the direction of what follows.
fn plain(text: &str, longest: usize) -> String {
    let seen: String = text
        .chars()
        .filter(|c| !unseen(*c))
        // Line breaks and tabs part words, so they leave a space behind.
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        .filter(|c| !c.is_control())
        .collect();
    let line = seen.split_whitespace().collect::<Vec<_>>().join(" ");
    let cut: String = line.chars().take(longest).collect();
    // Joiners alone show nothing.
    if cut
        .chars()
        .all(|c| matches!(c, ' ' | '\u{200c}' | '\u{200d}'))
    {
        return String::new();
    }
    cut.trim_end().to_string()
}

fn unseen(c: char) -> bool {
    matches!(
        c,
        '\u{ad}'
            | '\u{34f}'
            | '\u{61c}'
            | '\u{115f}'
            | '\u{1160}'
            | '\u{17b4}'
            | '\u{17b5}'
            | '\u{180b}'..='\u{180f}'
            // Not U+200C and U+200D: scripts and emoji are written with them.
            | '\u{200b}'
            | '\u{200e}'
            | '\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}'
            | '\u{3164}'
            | '\u{feff}'
            | '\u{ffa0}'
            | '\u{fff9}'..='\u{fffb}'
            | '\u{e0000}'..='\u{e007f}'
    )
}

/// Whether the event is a meeting by the rules of the spec, "What counts as a meeting".
pub fn is_meeting(event: &CalendarEvent, rules: &MeetingRules) -> bool {
    let wanted = match event.kind {
        EventKind::Default => rules.without_guests || event.guests || event.join_url.is_some(),
        // Google allows no guests on focus time: asking for them would leave its switch dead.
        EventKind::FocusTime => rules.focus_time,
        EventKind::Other => false,
    };
    let length = event.end - event.start;
    wanted
        && event.busy
        && event.answer != OwnAnswer::Declined
        && length > Duration::zero()
        && length <= LONGEST_MEETING
}

/// The events that count, by start. The copies of one meeting (`uid` and start), as two
/// accounts or calendars have it, are one.
pub fn meetings(
    events: impl IntoIterator<Item = CalendarEvent>,
    rules: &MeetingRules,
) -> Vec<CalendarEvent> {
    let mut events: Vec<_> = events.into_iter().collect();
    events.sort_by(|a, b| (a.start, &a.uid).cmp(&(b.start, &b.uid)));
    events
        // Events without a uid cannot be told to be the same.
        .chunk_by(|a, b| !a.uid.is_empty() && a.uid == b.uid && a.start == b.start)
        .filter_map(|copies| meeting(copies, rules))
        .collect()
}

/// The accepted copies decide when there is one, else all: a deciding copy that is declined
/// or shown as free makes it no meeting.
fn meeting(copies: &[CalendarEvent], rules: &MeetingRules) -> Option<CalendarEvent> {
    let accepted = copies.iter().any(|c| c.answer == OwnAnswer::Accepted);
    let deciding = || {
        copies
            .iter()
            .filter(move |c| !accepted || c.answer == OwnAnswer::Accepted)
    };
    if deciding().any(|c| c.answer == OwnAnswer::Declined || !c.busy) {
        return None;
    }
    let mut shown = deciding()
        .filter(|c| is_meeting(c, rules))
        .max_by_key(|c| c.end)?
        .clone();
    if shown.title == NO_TITLE {
        if let Some(titled) = copies.iter().find(|c| c.title != NO_TITLE) {
            shown.title.clone_from(&titled.title);
        }
    }
    shown.join_url = shown
        .join_url
        .or_else(|| copies.iter().find_map(|c| c.join_url.clone()));
    shown.url = shown
        .url
        .or_else(|| copies.iter().find_map(|c| c.url.clone()));
    Some(shown)
}

/// Meetings that touch or overlap are one; the title is that of the one that runs at `now`
/// and ends last.
pub fn running(meetings: &[CalendarEvent], now: DateTime<Utc>) -> Option<Running> {
    let mut by_start: Vec<_> = meetings.iter().collect();
    by_start.sort_by_key(|meeting| meeting.start);
    let mut chains: Vec<(DateTime<Utc>, DateTime<Utc>)> = Vec::new();
    for meeting in &by_start {
        match chains.last_mut() {
            Some((_, until)) if meeting.start <= *until => *until = meeting.end.max(*until),
            _ => chains.push((meeting.start, meeting.end)),
        }
    }
    let (_, until) = chains
        .into_iter()
        .find(|(starts, until)| *starts <= now && now < *until)?;
    let runs = || by_start.iter().filter(|m| m.start <= now && now < m.end);
    let current = runs().max_by_key(|m| m.end)?;
    let starts = runs().map(|m| m.start).max()?;
    Some(Running {
        title: current.title.clone(),
        starts,
        until,
    })
}

/// The first meeting that starts after `now`.
pub fn next_after(meetings: &[CalendarEvent], now: DateTime<Utc>) -> Option<&CalendarEvent> {
    meetings
        .iter()
        .filter(|meeting| meeting.start > now)
        .min_by_key(|meeting| meeting.start)
}

/// What an answer that is no success means.
pub fn google_error(status: u16, body: &str) -> GoogleError {
    if status == 401 {
        return GoogleError::Expired;
    }
    if status == 429 {
        return GoogleError::Limited;
    }
    if status != 403 {
        return GoogleError::Other(status);
    }
    let body: Value = serde_json::from_str(body).unwrap_or(Value::Null);
    let error = &body["error"];
    // The API's errors are an object; those of the sign-in pages are a word.
    let mut words: Vec<String> = error.as_str().map(reason_word).into_iter().collect();
    for list in ["errors", "details"] {
        for entry in error[list].as_array().into_iter().flatten() {
            for field in ["domain", "reason"] {
                words.extend(entry[field].as_str().map(reason_word));
            }
        }
    }
    let says = |any: &[&str]| words.iter().any(|word| any.contains(&word.as_str()));
    // Before the limits: Google files it under `usageLimits` too.
    if says(&["accessnotconfigured", "servicedisabled"]) {
        return GoogleError::NotEnabled;
    }
    if says(&["usagelimits", "ratelimitexceeded", "userratelimitexceeded"]) {
        return GoogleError::Limited;
    }
    if says(&["domainpolicy", "adminpolicyenforced"]) {
        let sentence = error["message"]
            .as_str()
            .or_else(|| body["error_description"].as_str())
            .unwrap_or("");
        return GoogleError::Blocked(plain(sentence, LONGEST_SENTENCE));
    }
    GoogleError::Other(status)
}

/// `RATE_LIMIT_EXCEEDED` and `rateLimitExceeded` are one reason.
fn reason_word(text: &str) -> String {
    text.replace('_', "").to_ascii_lowercase()
}
