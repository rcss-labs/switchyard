//! The owner's Google calendars (`docs/api.md`, "Calendar and held notifications").

use crate::model::ConnectorState;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Deserializer, Serialize};

/// `Settings.calendar`. `settings.save` replaces the whole of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CalendarSettings {
    /// Hold notifications during meetings.
    pub hold: bool,
    /// Events without guests and without a call link count too.
    pub without_guests: bool,
    /// Focus time counts too.
    pub focus_time: bool,
    /// How long before a meeting the owner is told that agents wait; 0: not at all.
    pub before_minutes: u32,
    /// Only what the owner changed: a calendar that is not named is on when it is its
    /// account's primary one.
    pub calendars: Vec<CalendarChoice>,
}

impl Default for CalendarSettings {
    fn default() -> Self {
        Self {
            hold: true,
            without_guests: false,
            focus_time: false,
            before_minutes: 10,
            calendars: Vec::new(),
        }
    }
}

/// Whether the owner has one calendar of one account on or off.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CalendarChoice {
    pub account: String,
    pub id: String,
    pub on: bool,
}

/// The answer of `calendar.accounts`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CalendarAccounts {
    /// Absent: no client, so nothing can be signed in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_id: Option<String>,
    /// Only while a sign-in waits, and for a while after one failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sign_in: Option<SignInState>,
    #[serde(default)]
    pub accounts: Vec<CalendarAccount>,
    /// When Google was last asked and answered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignInState {
    pub state: SignInStep,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SignInStep {
    Waiting,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CalendarAccount {
    /// The address, or the name of the primary calendar.
    pub account: String,
    /// `connected`, `refused` or `unreachable`.
    pub state: ConnectorState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
    #[serde(default)]
    pub calendars: Vec<CalendarEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CalendarEntry {
    pub id: String,
    pub name: String,
    pub primary: bool,
    pub on: bool,
}

/// The answer of `calendar.now`: the row above the Inbox.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CalendarNow {
    /// The next meeting, when it starts within 2 hours.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next: Option<NextMeeting>,
    /// Whole minutes until `next` starts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub free_minutes: Option<u32>,
    /// The meeting that runs now, held or not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meeting: Option<MeetingNow>,
    /// An account that cannot be read, as a sentence.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
}

/// The title is a stranger's text: apps show it as plain text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NextMeeting {
    pub title: String,
    pub start: DateTime<Utc>,
    pub end: DateTime<Utc>,
    /// The call, only `https`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub join_url: Option<String>,
    /// The event in Google Calendar.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MeetingNow {
    pub title: String,
    pub until: DateTime<Utc>,
}

/// `calendar.set_client`. An empty `client_id` disconnects. The secret is never shown.
#[derive(Clone, Serialize, Deserialize)]
pub struct SetClientParams {
    pub client_id: String,
    #[serde(default, deserialize_with = "hidden_text")]
    pub secret: Option<String>,
}

impl std::fmt::Debug for SetClientParams {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SetClientParams")
            .field("client_id", &self.client_id)
            .field("secret", &self.secret.as_ref().map(|_| "<redacted>"))
            .finish()
    }
}

/// serde's own type errors quote the input, so this one does not come from it.
fn hidden_text<'de, D: Deserializer<'de>>(input: D) -> Result<Option<String>, D::Error> {
    match serde_json::Value::deserialize(input)? {
        serde_json::Value::Null => Ok(None),
        serde_json::Value::String(text) => Ok(Some(text)),
        _ => Err(serde::de::Error::custom("secret must be text")),
    }
}

/// `calendar.remove_account`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoveAccountParams {
    pub account: String,
}

/// The answer of `calendar.sign_in`: what the app opens in the owner's browser.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignInAnswer {
    pub url: String,
}
