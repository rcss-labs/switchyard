//! `calendar.*`: the owner's Google calendars (docs/api.md, "Calendar and held notifications").

pub(crate) mod accounts;
mod now;
mod oauth;
pub(crate) mod rounds;
mod signin;

use super::*;
use std::collections::BTreeMap;
use switchyard_proto::{ConnectorState, Event, SignInState};

/// Why an account needs the owner again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoginEnd {
    /// Google takes its refresh token no more.
    Expired,
    /// An administrator does not allow the app; Google's own sentence.
    Blocked(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CalendarError {
    NoClient,
    Expired,
    Refused(String),
    Unreachable(String),
    Limited,
    KeyStore(String),
}

/// What the calendar keeps in memory (the field `Engine.calendar`). No lock is held across an
/// await, and no two of them at once.
#[derive(Default)]
// Read and written by Tasks 2 to 4; they remove this.
#[allow(dead_code)]
pub(crate) struct CalendarState {
    /// What was last seen, which several parts read.
    pub(crate) seen: Mutex<Seen>,
    /// `notify_one` asks the loop for a round now.
    pub(crate) wanted: tokio::sync::Notify,
    /// Each part belongs to the file it is named after. `rounds` holds the events, from which
    /// the meetings in memory are worked out.
    pub(crate) accounts: accounts::Kept,
    pub(crate) signin: signin::Kept,
    pub(crate) rounds: rounds::Kept,
    pub(crate) now: now::Kept,
}

#[derive(Default)]
// Filled by Tasks 2 to 4; they remove this.
#[allow(dead_code)]
pub(crate) struct Seen {
    /// By the account's name. One without an entry was not asked yet.
    pub(crate) accounts: BTreeMap<String, AccountSeen>,
    pub(crate) checked_at: Option<DateTime<Utc>>,
    pub(crate) sign_in: Option<SignInState>,
    /// When `calendar.accounts` last asked for a round.
    pub(crate) card_asked: Option<DateTime<Utc>>,
}

#[derive(Default)]
// Filled by Tasks 2 to 4; they remove this.
#[allow(dead_code)]
pub(crate) struct AccountSeen {
    pub(crate) state: ConnectorState,
    pub(crate) problem: Option<String>,
    pub(crate) calendars: Vec<CalendarSeen>,
}

/// One calendar of an account's list.
// Filled by Tasks 3 and 4; they remove this.
#[allow(dead_code)]
pub(crate) struct CalendarSeen {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) primary: bool,
}

impl Engine {
    /// Tells the apps to ask again.
    // Used by Tasks 2 to 4; they remove this.
    #[allow(dead_code)]
    pub(crate) fn calendar_changed(&self) {
        self.bus.publish(&Event::CalendarChanged {});
    }

    /// `calendar.accounts` asks for a round, at most once a minute: the apps call it for every
    /// `calendar_changed`, which a round may send.
    pub(crate) fn calendar_card_opened(&self) {
        let now = self.now();
        let mut seen = self.calendar.seen.lock().unwrap();
        if seen
            .card_asked
            .is_some_and(|asked| (now - asked).num_seconds() < 60)
        {
            return;
        }
        seen.card_asked = Some(now);
        drop(seen);
        self.calendar.wanted.notify_one();
    }

    /// A changed choice or rule is asked about at once.
    pub(crate) fn calendar_settings_saved(&self, before: &Settings, after: &Settings) {
        if before.calendar != after.calendar {
            self.calendar.wanted.notify_one();
        }
    }
}
