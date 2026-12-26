//! `calendar.now`: the row above the Inbox, and the word before a meeting.

use super::*;
use switchyard_proto::CalendarNow;

#[derive(Default)]
pub(crate) struct Kept {}

impl Engine {
    pub(crate) fn calendar_now(&self) -> CalendarNow {
        CalendarNow::default()
    }
}
