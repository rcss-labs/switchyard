//! The recorder: what `emit_session` and `hook.event` tell, added up in memory. No `await`,
//! file or network here; the callers never wait.

use super::Copy;
use chrono::{DateTime, Utc};
use switchyard_proto::{HookEvent, Session};

pub(crate) struct Recorder {
    started_at: DateTime<Utc>,
}

impl Recorder {
    pub(crate) fn new(started_at: DateTime<Utc>) -> Self {
        Self { started_at }
    }

    /// A session as it was told to the apps.
    pub(crate) fn observe(&self, _session: &Session, _now: DateTime<Utc>) {
        // Not built yet.
    }

    /// A hook event of the session, or of one of its subagents.
    pub(crate) fn hook(&self, _session: &Session, _event: &HookEvent, _now: DateTime<Utc>) {
        // Not built yet.
    }

    /// The figures of now. `alive` are the ids of the agents that still exist; what the others
    /// added stays in the totals without their names.
    // The sender's task removes this.
    #[allow(dead_code)]
    pub(crate) fn copy(&self, now: DateTime<Utc>, _alive: &[String]) -> Copy {
        Copy {
            at: now,
            started_at: self.started_at,
            ..Default::default()
        }
    }
}
