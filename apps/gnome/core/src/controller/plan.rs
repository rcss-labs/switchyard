//! `plan.*`: the plan is read while its screen is shown, after a change and after a reconnect.
//! While it is closed only the mark needs it: read without looking, at most once a minute. While
//! the window is minimised nothing is read. "Seen" moves when the owner leaves the screen or marks
//! it.

use super::Controller;
use crate::error::{RpcError, RpcResult};
use serde_json::{json, Value};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};
use switchyard_proto::{method, PlanEdit};

/// Between two reads for the mark.
const MARK_EVERY: Duration = Duration::from_secs(60);

/// The read for the mark of a closed screen.
#[derive(Default)]
pub(super) struct Mark {
    /// Something has changed since it was read.
    stale: bool,
    read_at: Option<Instant>,
}

impl Controller {
    pub fn plan_show(&self) {
        self.inner.plan_shown.store(true, Ordering::SeqCst);
        // The owner is looking again: the next leave tells of it.
        self.inner.seen_owed.store(false, Ordering::SeqCst);
        self.load_plan();
    }

    pub fn plan_hide(&self) {
        let was = self.inner.plan_shown.swap(false, Ordering::SeqCst);
        // What was never read was not seen.
        if was && self.snapshot().plan.is_some() {
            self.mark_plan_seen();
        }
    }

    /// Off the screen without the owner having left it: "seen" stays where it was.
    pub fn plan_close(&self) {
        self.inner.plan_shown.store(false, Ordering::SeqCst);
    }

    pub(super) fn plan_changed(&self) {
        if self.inner.plan_shown.load(Ordering::SeqCst) {
            self.load_plan();
        } else {
            self.inner.plan_mark.lock().unwrap().stale = true;
            self.plan_tick(Instant::now());
        }
    }

    /// After a connect: the Core that is there now may keep no plan.
    pub(super) fn plan_after_connect(&self) {
        if crate::plan::supported(&self.snapshot().capabilities) {
            // A new connection is read at once.
            self.inner.plan_mark.lock().unwrap().read_at = None;
            self.plan_changed();
            self.resend_seen();
        } else {
            self.update(|s| {
                s.plan = None;
                s.plan_error = None;
            });
        }
    }

    /// The plan of the screen that is on show.
    pub fn load_plan(&self) {
        if !self.inner.plan_paused.load(Ordering::SeqCst) {
            self.inner.plan_mark.lock().unwrap().stale = false;
            self.get_plan(json!({}));
        }
    }

    /// The plan for the mark or the settings: Core answers from what it holds.
    pub fn read_plan_quietly(&self) {
        if !self.inner.plan_paused.load(Ordering::SeqCst) {
            self.get_plan(json!({"look": false}));
        }
    }

    /// Reads for the mark what a change has left unread, when it is time.
    pub fn plan_tick(&self, now: Instant) {
        if self.inner.plan_shown.load(Ordering::SeqCst)
            || self.inner.plan_paused.load(Ordering::SeqCst)
        {
            return;
        }
        {
            let mut mark = self.inner.plan_mark.lock().unwrap();
            let soon = mark.read_at.is_some_and(|at| now < at + MARK_EVERY);
            if !mark.stale || soon {
                return;
            }
            mark.stale = false;
            mark.read_at = Some(now);
        }
        self.read_plan_quietly();
    }

    /// Whether the window is minimised.
    pub fn plan_pause(&self, paused: bool) {
        if self.inner.plan_paused.swap(paused, Ordering::SeqCst) == paused || paused {
            return;
        }
        if self.inner.plan_shown.load(Ordering::SeqCst) {
            self.load_plan();
        } else {
            self.plan_tick(Instant::now());
        }
    }

    fn get_plan(&self, params: Value) {
        let this = self.clone();
        self.take_plan(method::PLAN_GET, params, move |answer| {
            // A lost connection is said by the app as a whole.
            let why = match answer {
                Ok(()) | Err(RpcError::Disconnected) => return,
                Err(RpcError::Local(why)) => why,
                Err(e) => format!("The plan could not be read: {e}"),
            };
            this.update(|s| s.plan_error = Some(why));
        });
    }

    pub fn mark_plan_seen(&self) {
        let supported = crate::plan::supported(&self.snapshot().capabilities);
        self.inner.seen_owed.store(!supported, Ordering::SeqCst);
        let this = self.clone();
        self.take_plan(method::PLAN_SEEN, json!({}), move |answer| {
            if answer.is_err() {
                this.inner.seen_owed.store(true, Ordering::SeqCst);
            }
        });
    }

    /// Tells Core of a look that it could not be told of, unless the owner is looking again.
    pub fn resend_seen(&self) {
        let shown = self.inner.plan_shown.load(Ordering::SeqCst);
        if !shown && self.inner.seen_owed.swap(false, Ordering::SeqCst) {
            self.mark_plan_seen();
        }
    }

    pub fn edit_plan(&self, edit: PlanEdit, done: impl FnOnce(RpcResult<()>) + Send + 'static) {
        match serde_json::to_value(edit) {
            Ok(params) => self.take_plan(method::PLAN_EDIT, params, done),
            Err(e) => done(Err(RpcError::Local(e.to_string()))),
        }
    }

    /// Asks for a plan and keeps it, unless the answer of a later question is already there.
    fn take_plan(
        &self,
        method: &str,
        params: Value,
        done: impl FnOnce(RpcResult<()>) + Send + 'static,
    ) {
        if !crate::plan::supported(&self.snapshot().capabilities) {
            return;
        }
        let asked = self.inner.plan_asked.fetch_add(1, Ordering::SeqCst) + 1;
        let this = self.clone();
        self.request::<Value>(method, params, move |answer| {
            let answer = answer.and_then(|v| crate::plan::read(v).map_err(RpcError::Local));
            done(answer.map(|mut plan| {
                if this.inner.plan_taken.fetch_max(asked, Ordering::SeqCst) >= asked {
                    return;
                }
                let state = this.snapshot();
                let same = state.plan.as_deref().is_some_and(|kept| kept.same(&plan));
                if !same || state.plan_error.is_some() {
                    plan.number = asked;
                    this.update(|s| {
                        if !same {
                            s.plan = Some(Arc::new(plan));
                        }
                        s.plan_error = None;
                    });
                }
            }));
        });
    }
}
