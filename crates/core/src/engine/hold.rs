//! Held notifications: the gate in front of the notices and the one summary after it
//! (docs/api.md, "Calendar and held notifications"). Nothing is held yet.

use super::*;
use std::path::Path;
use switchyard_proto::Hold;

/// The meeting that holds, as the calendar loop sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MeetingHold {
    pub title: String,
    pub until: DateTime<Utc>,
    /// The start of the chain: one that began before "Show them now" holds no more.
    pub starts: DateTime<Utc>,
}

/// What the hold keeps (the field `Engine.hold`).
pub(crate) struct Holder {}

impl Holder {
    pub(crate) fn load(_data_dir: &Path) -> Self {
        Self {}
    }
}

/// Ends the holds that are over.
pub(crate) async fn hold_loop(_engine: Arc<Engine>) {}

impl Engine {
    pub fn hold_get(&self) -> Hold {
        Hold::default()
    }

    pub fn hold_start(&self, _minutes: u32) -> ApiResult {
        Err(conflict("Notifications cannot be held yet."))
    }

    pub fn hold_release(&self) -> ApiResult {
        to_value(&self.hold_get())
    }

    /// From the calendar loop: `Some` begins or prolongs a hold, `None` ends the calendar's part.
    /// Never called between a start of Core and the end of the first round: a `None` then would
    /// send the summary in the middle of a meeting that is not known yet.
    pub fn hold_set_meeting(&self, _meeting: Option<MeetingHold>) {}

    /// Once, at the start of Core: takes up what was held before it.
    pub(crate) fn hold_recover(&self) {}
}
