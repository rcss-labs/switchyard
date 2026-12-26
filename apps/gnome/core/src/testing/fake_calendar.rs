//! `calendar.*` and `hold.*` of the fake Core, from the contract's fixtures.

use super::fake_core::{FakeData, Outcome};
use serde_json::{json, Value};
use switchyard_proto::*;

const ACCOUNTS: &str =
    include_str!("../../../../../crates/proto/tests/fixtures/calendar_accounts.json");
const NOW: &str = include_str!("../../../../../crates/proto/tests/fixtures/calendar_now.json");
const HOLD: &str = include_str!("../../../../../crates/proto/tests/fixtures/hold.json");

pub struct FakeCalendar {
    pub accounts: CalendarAccounts,
    pub now: CalendarNow,
    pub hold: Hold,
    /// Which of the two capabilities are said.
    pub offers_calendar: bool,
    pub offers_hold: bool,
    /// How many `calendar.accounts` still say `waiting` after the sign-in's connection closed.
    pub linger: u32,
    /// What `calendar.sign_in` answers.
    pub sign_in_url: String,
    closing: Option<u32>,
}

pub fn enable_calendar(data: &mut FakeData) {
    let read = "a fixture of the contract";
    data.calendar = Some(FakeCalendar {
        accounts: serde_json::from_str(ACCOUNTS).expect(read),
        now: serde_json::from_str(NOW).expect(read),
        hold: serde_json::from_str(HOLD).expect(read),
        offers_calendar: true,
        offers_hold: true,
        linger: 0,
        sign_in_url: "http://127.0.0.1:9/o/oauth2/v2/auth".into(),
        closing: None,
    });
}

/// Core's `on` is what is stored: a calendar that is not named is on when it is primary.
pub(super) fn apply_settings(data: &mut FakeData) {
    let choices = data.settings.calendar.calendars.clone();
    let accounts = data.calendar.iter_mut();
    for account in accounts.flat_map(|c| &mut c.accounts.accounts) {
        for entry in &mut account.calendars {
            let chosen = choices
                .iter()
                .find(|c| c.account == account.account && c.id == entry.id);
            entry.on = chosen.map_or(entry.primary, |c| c.on);
        }
    }
}

/// The connection of a sign-in closed. True when one was waiting.
pub(super) fn sign_in_closed(data: &mut FakeData) -> bool {
    let Some(calendar) = &mut data.calendar else {
        return false;
    };
    let waits = |s: &SignInState| s.state == SignInStep::Waiting;
    let waited = calendar.accounts.sign_in.as_ref().is_some_and(waits);
    if waited && calendar.linger > 0 {
        calendar.closing = Some(calendar.linger);
        return false;
    }
    if waited {
        calendar.accounts.sign_in = None;
    }
    waited
}

pub(super) fn answer(
    data: &mut FakeData,
    name: &str,
    params: &Value,
    events: &mut Vec<Event>,
) -> Option<Outcome> {
    if !name.starts_with("calendar.") && !name.starts_with("hold.") {
        return None;
    }
    let calendar = data.calendar.as_mut()?;
    let offered = match name.starts_with("hold.") {
        true => calendar.offers_hold,
        false => calendar.offers_calendar,
    };
    if !offered {
        return None;
    }
    if name == "calendar.accounts" {
        match calendar.closing {
            Some(0) => {
                calendar.accounts.sign_in = None;
                calendar.closing = None;
            }
            Some(left) => calendar.closing = Some(left - 1),
            None => {}
        }
    }
    let accounts = &mut calendar.accounts;
    Some(match name {
        "calendar.accounts" => Ok(json!(accounts)),
        "calendar.now" => Ok(json!(calendar.now)),
        "calendar.set_client" => {
            if accounts.sign_in.as_ref().map(|s| s.state) == Some(SignInStep::Waiting) {
                return Some(Err((-32005, "A sign-in waits.".into())));
            }
            let id = params["client_id"].as_str().unwrap_or_default();
            if id.is_empty() {
                *accounts = CalendarAccounts::default();
                calendar.now = CalendarNow::default();
            } else if !id.ends_with(".apps.googleusercontent.com") {
                return Some(Err((
                    error_code::INVALID_PARAMS,
                    "This is not a client ID of Google.".into(),
                )));
            } else {
                accounts.client_id = Some(id.into());
            }
            events.push(Event::CalendarChanged {});
            Ok(json!(accounts))
        }
        "calendar.sign_in" => {
            accounts.sign_in = Some(SignInState {
                state: SignInStep::Waiting,
                problem: None,
            });
            events.push(Event::CalendarChanged {});
            Ok(json!({"url": calendar.sign_in_url}))
        }
        "calendar.remove_account" => {
            let gone = params["account"].as_str().unwrap_or_default();
            accounts.accounts.retain(|a| a.account != gone);
            events.push(Event::CalendarChanged {});
            Ok(json!(accounts))
        }
        "hold.get" => Ok(json!(calendar.hold)),
        "hold.start" => {
            let minutes = params["minutes"].as_i64().unwrap_or_default();
            calendar.hold = Hold {
                on: true,
                reason: Some(HoldReason::Manual),
                until: Some(chrono::Utc::now() + chrono::Duration::minutes(minutes)),
                held: calendar.hold.held,
            };
            events.push(Event::HoldChanged {});
            Ok(json!(calendar.hold))
        }
        "hold.release" => {
            calendar.hold = Hold::default();
            events.push(Event::HoldChanged {});
            Ok(json!(calendar.hold))
        }
        _ => Err((error_code::METHOD_NOT_FOUND, "method not found".into())),
    })
}
