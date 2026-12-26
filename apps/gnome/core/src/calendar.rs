//! The owner's Google calendars and held notifications (`docs/api.md`, "Calendar and held
//! notifications"): what is kept of Core's answers, the card of Settings, the row above the Inbox
//! and the tray entry. A meeting's title is a stranger's text: everything here is plain text.

use crate::state::AppState;
use chrono::{DateTime, TimeZone, Utc};
use switchyard_proto::*;

/// What Core answered last. Empty without the capability, and after the connection was lost.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CalendarState {
    pub accounts: Option<CalendarAccounts>,
    pub now: Option<CalendarNow>,
    pub hold: Option<Hold>,
    /// Why `calendar.accounts` could not be read.
    pub error: Option<String>,
    /// This app holds the connection of a sign-in.
    pub signing_in: bool,
    /// A `calendar.set_client` is on its way.
    pub saving_client: bool,
    /// Something this app was doing went with the connection.
    pub lost: bool,
    /// Switches that Core has not answered with yet.
    pub(crate) edits: Vec<Edit>,
    /// The number of the question each answer belongs to: an older one does not win.
    pub(crate) accounts_at: u64,
    pub(crate) now_at: u64,
    pub(crate) hold_at: u64,
}

/// One switch on its way.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Edit {
    pub(crate) id: u64,
    pub(crate) change: CalendarChange,
    /// The number from which on an answer of `calendar.accounts` has it.
    pub(crate) saved_at: Option<u64>,
}

/// Said after a connection took an action with it.
pub const LOST: &str = "The connection to Switchyard Core was lost. Check whether it was done.";

impl CalendarState {
    /// False when a newer answer is here already.
    pub(crate) fn take_accounts(
        &mut self,
        ticket: u64,
        result: crate::RpcResult<CalendarAccounts>,
    ) -> bool {
        if ticket <= self.accounts_at {
            return false;
        }
        match result {
            Ok(accounts) => {
                self.accounts_at = ticket;
                self.accounts = Some(accounts);
                self.error = None;
                self.edits
                    .retain(|e| e.saved_at.is_none_or(|at| ticket < at));
                true
            }
            Err(crate::RpcError::Disconnected) => false,
            Err(e) => {
                self.accounts_at = ticket;
                self.error = Some(e.user_message());
                false
            }
        }
    }

    pub(crate) fn take_now(&mut self, ticket: u64, result: crate::RpcResult<CalendarNow>) {
        if let (true, Ok(now)) = (ticket > self.now_at, result) {
            self.now_at = ticket;
            self.now = Some(now);
        }
    }

    pub(crate) fn take_hold(&mut self, ticket: u64, result: crate::RpcResult<Hold>) {
        if let (true, Ok(hold)) = (ticket > self.hold_at, result) {
            self.hold_at = ticket;
            self.hold = Some(hold);
        }
    }

    /// Whether Core's listener waits for Google's answer.
    pub(crate) fn waits(&self) -> bool {
        let sign_in = self.accounts.as_ref().and_then(|a| a.sign_in.as_ref());
        sign_in.is_some_and(|s| s.state == SignInStep::Waiting)
    }
}

/// What the card of Settings shows.
#[derive(Debug, Clone, PartialEq)]
pub struct CalendarView {
    /// Instead of everything else: nothing was read yet.
    pub words: Option<String>,
    pub client_id: Option<String>,
    pub connected: bool,
    pub accounts: Vec<CalendarAccount>,
    pub waiting: bool,
    /// Only the app that holds the connection can cancel.
    pub can_cancel: bool,
    /// Why the last sign-in failed.
    pub failed: Option<String>,
    /// An action that was lost, or why the list could not be read again.
    pub trouble: Option<String>,
    pub saving: bool,
    pub settings: CalendarSettings,
}

impl CalendarView {
    /// None for a Core without the capability: then nothing is shown.
    pub fn of(state: &AppState) -> Option<CalendarView> {
        if !state.has(CAPABILITY_CALENDAR) {
            return None;
        }
        let kept = &state.calendar;
        let answer = kept.accounts.clone();
        let words = match (&answer, &kept.error) {
            (Some(_), _) => None,
            (None, Some(why)) => Some(why.clone()),
            (None, None) => Some("Loading...".to_string()),
        };
        let answer = answer.unwrap_or_default();
        let settings = state.settings.as_ref().map(|s| s.calendar.clone());
        let mut settings = settings.unwrap_or_default();
        let mut accounts = answer.accounts;
        // Core's `on` counts; only what is on its way lies over it.
        for edit in &kept.edits {
            if edit.saved_at.is_none() {
                edit.change.apply(&mut settings);
            }
            if let CalendarChange::Calendar { account, id, on } = &edit.change {
                accounts
                    .iter_mut()
                    .filter(|a| &a.account == account)
                    .flat_map(|a| &mut a.calendars)
                    .filter(|c| &c.id == id)
                    .for_each(|c| c.on = *on);
            }
        }
        let failed = answer
            .sign_in
            .as_ref()
            .filter(|s| s.state == SignInStep::Failed)
            .and_then(|s| s.problem.clone());
        Some(CalendarView {
            words,
            client_id: answer.client_id,
            connected: accounts
                .iter()
                .any(|a| a.state == ConnectorState::Connected),
            accounts,
            waiting: kept.signing_in || kept.waits(),
            can_cancel: kept.signing_in,
            failed: failed.filter(|_| !kept.signing_in),
            trouble: match kept.lost {
                true => Some(LOST.to_string()),
                false => kept.accounts.as_ref().and(kept.error.clone()),
            },
            saving: kept.saving_client,
            settings,
        })
    }
}

/// The state of an account in the card's words.
pub fn state_words(state: ConnectorState) -> &'static str {
    match state {
        ConnectorState::Connected => "Connected",
        ConnectorState::Refused => "Sign in again",
        _ => "Not reachable",
    }
}

/// One change of `Settings.calendar`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CalendarChange {
    Hold(bool),
    WithoutGuests(bool),
    FocusTime(bool),
    BeforeMeeting(bool),
    Calendar {
        account: String,
        id: String,
        on: bool,
    },
}

/// How long before a meeting the switch writes.
pub const BEFORE_MINUTES: u32 = 10;

impl CalendarChange {
    pub fn apply(&self, settings: &mut CalendarSettings) {
        match self {
            CalendarChange::Hold(on) => settings.hold = *on,
            CalendarChange::WithoutGuests(on) => settings.without_guests = *on,
            CalendarChange::FocusTime(on) => settings.focus_time = *on,
            CalendarChange::BeforeMeeting(on) => {
                settings.before_minutes = if *on { BEFORE_MINUTES } else { 0 }
            }
            CalendarChange::Calendar { account, id, on } => {
                let found = settings
                    .calendars
                    .iter_mut()
                    .find(|c| &c.account == account && &c.id == id);
                match found {
                    Some(choice) => choice.on = *on,
                    None => settings.calendars.push(CalendarChoice {
                        account: account.clone(),
                        id: id.clone(),
                        on: *on,
                    }),
                }
            }
        }
    }
}

/// Whether the address of a sign-in may be opened: Google's, or a stand-in on this computer.
pub fn may_open(url: &str) -> bool {
    if url.starts_with("https://accounts.google.com/") {
        return true;
    }
    // Only a port may follow: "127.0.0.1:80@example.org" is another computer.
    url.strip_prefix("http://127.0.0.1:").is_some_and(|rest| {
        let port = rest.split(['/', '?']).next().unwrap_or_default();
        !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit())
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RowButton {
    Release,
    Settings,
    /// Only an `https` address.
    Join(String),
}

impl RowButton {
    pub fn label(&self) -> &'static str {
        match self {
            RowButton::Release => "Show them now",
            RowButton::Settings => "Settings",
            RowButton::Join(_) => "Join",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub text: String,
    pub button: Option<RowButton>,
}

/// The row above the Inbox: the first form that applies, or none. Times are said in the zone of
/// `clock`, and the minutes are counted from it.
pub fn row_text<Tz: TimeZone>(
    now: Option<&CalendarNow>,
    hold: Option<&Hold>,
    clock: &DateTime<Tz>,
) -> Option<Row>
where
    Tz::Offset: std::fmt::Display,
{
    let time = |t: DateTime<Utc>| {
        t.with_timezone(&clock.timezone())
            .format("%H:%M")
            .to_string()
    };
    let clock = clock.with_timezone(&Utc);
    let row = |text: String, button| Some(Row { text, button });
    // A meeting that is over is not named, also while Core still holds for it.
    let meeting = now
        .and_then(|n| n.meeting.as_ref())
        .filter(|m| m.until > clock);
    if let Some(hold) = hold.filter(|h| h.on) {
        let release = Some(RowButton::Release);
        if let (Some(HoldReason::Meeting), Some(meeting)) = (hold.reason, meeting) {
            let held = match hold.held {
                0 => "notifications are held".to_string(),
                1 => "1 notification held".to_string(),
                n => format!("{n} notifications held"),
            };
            let until = time(meeting.until);
            let title = &meeting.title;
            return row(
                format!("In a meeting until {until}: {title} \u{b7} {held}"),
                release,
            );
        }
        let mut text = "Notifications are held".to_string();
        if let Some(until) = hold.until {
            text += &format!(" until {}", time(until));
        }
        if hold.held > 0 {
            text += &format!(" \u{b7} {} held", hold.held);
        }
        return row(text, release);
    }
    let now = now?;
    if let Some(problem) = &now.problem {
        return row(
            format!("Google Calendar: {problem}"),
            Some(RowButton::Settings),
        );
    }
    if let Some(meeting) = meeting {
        let until = time(meeting.until);
        return row(
            format!("In a meeting until {until}: {}", meeting.title),
            None,
        );
    }
    let next = now.next.as_ref().filter(|n| n.end > clock)?;
    let free = match (next.start - clock).num_minutes().max(0) {
        0 => "Now".to_string(),
        1 => "Free for 1 minute".to_string(),
        n => format!("Free for {n} minutes"),
    };
    let join = next.join_url.as_ref().filter(|u| u.starts_with("https://"));
    row(
        format!(
            "{free} \u{b7} {} at {} ({} min)",
            next.title,
            time(next.start),
            (next.end - next.start).num_minutes()
        ),
        join.map(|u| RowButton::Join(u.clone())),
    )
}

/// The entry of the tray menu about the hold.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrayEntry {
    pub label: String,
    /// True: it ends the hold. False: it starts one of an hour.
    pub release: bool,
}

pub const HOLD_MINUTES: u32 = 60;

pub fn tray_entry(state: &AppState) -> Option<TrayEntry> {
    if !state.has(CAPABILITY_HOLD) || !state.is_connected() {
        return None;
    }
    Some(match state.calendar.hold.as_ref().filter(|h| h.on) {
        Some(hold) => TrayEntry {
            label: format!("Show held notifications ({})", hold.held),
            release: true,
        },
        None => TrayEntry {
            label: "Hold notifications for an hour".into(),
            release: false,
        },
    })
}
