//! `plan.*`: the plan is read while its screen is shown, after a change and after a reconnect.
//! While it is closed only the mark needs it: read without looking, at most once a minute, or at
//! once while Settings shows what agents are told. While the window is minimised nothing is read. "Seen" moves when the owner leaves the screen or marks
//! it, and only after a look that was answered; one that did not reach Core is not told later,
//! when it would cover changes that the owner never saw.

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
        // Seen is what an answer to this look shows.
        self.inner.plan_looked.store(false, Ordering::SeqCst);
        self.inner.plan_whole_seen.store(0, Ordering::SeqCst);
        self.load_plan();
    }

    /// The number of the plan that the screen shows whole, with its changes. Looking at single
    /// agents is not looking at what changed.
    pub fn plan_whole_shown(&self, number: Option<u64>) {
        let number = number.unwrap_or(0);
        self.inner.plan_whole.store(number, Ordering::SeqCst);
        if number > 0 && self.inner.plan_looked.load(Ordering::SeqCst) {
            self.inner.plan_whole_seen.store(number, Ordering::SeqCst);
        }
    }

    pub fn plan_hide(&self) {
        let was = self.inner.plan_shown.swap(false, Ordering::SeqCst);
        // What was not read was not seen.
        // A screen drawn before the newest changes did not show them.
        let whole = self.inner.plan_whole_seen.load(Ordering::SeqCst);
        let seen = self.inner.plan_looked.load(Ordering::SeqCst)
            && whole > 0
            && whole >= self.inner.plan_changes_from.load(Ordering::SeqCst);
        if was && seen {
            self.mark_plan_seen();
        }
    }

    /// Off the screen without the owner having left it: "seen" stays where it was.
    pub fn plan_close(&self) {
        self.inner.plan_shown.store(false, Ordering::SeqCst);
    }

    /// Whether the Settings page that shows what agents are told is on the screen.
    pub fn plan_in_settings(&self, shown: bool) {
        self.inner.plan_in_settings.store(shown, Ordering::SeqCst);
        if shown {
            self.inner.plan_mark.lock().unwrap().stale = true;
            self.plan_tick(Instant::now());
        }
    }

    pub(super) fn plan_changed(&self) {
        if self.inner.plan_shown.load(Ordering::SeqCst) {
            // Until it is read, what is on the screen is not what there is.
            self.inner.plan_looked.store(false, Ordering::SeqCst);
            self.load_plan();
        } else {
            self.inner.plan_mark.lock().unwrap().stale = true;
            self.plan_tick(Instant::now());
        }
    }

    /// After a connect: the Core that is there now may keep no plan.
    pub(super) fn plan_after_connect(&self) {
        self.inner.plan_whole_seen.store(0, Ordering::SeqCst);
        if crate::plan::supported(&self.snapshot().capabilities) {
            // A new connection is read at once.
            self.inner.plan_mark.lock().unwrap().read_at = None;
            self.plan_changed();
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
            self.get_plan(json!({}), true);
        }
    }

    /// The plan for the mark or the settings: Core answers from what it holds.
    pub fn read_plan_quietly(&self) {
        if !self.inner.plan_paused.load(Ordering::SeqCst) {
            self.get_plan(json!({"look": false}), false);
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
            let soon = !self.inner.plan_in_settings.load(Ordering::SeqCst)
                && mark.read_at.is_some_and(|at| now < at + MARK_EVERY);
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
            // Until it is read, what is on the screen is not what there is.
            self.inner.plan_looked.store(false, Ordering::SeqCst);
            self.load_plan();
        } else {
            self.plan_tick(Instant::now());
        }
    }

    /// `look`: for the screen, so that what comes is what the owner sees.
    fn get_plan(&self, params: Value, look: bool) {
        let this = self.clone();
        self.take_plan(method::PLAN_GET, params, look, move |answer| {
            if look {
                this.inner
                    .plan_looked
                    .store(answer.is_ok(), Ordering::SeqCst);
            } else if answer.is_err() {
                // What it should have brought is still to be read.
                this.inner.plan_mark.lock().unwrap().stale = true;
            }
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
        self.take_plan(method::PLAN_SEEN, json!({}), false, |_| {});
    }

    pub fn edit_plan(&self, edit: PlanEdit, done: impl FnOnce(RpcResult<()>) + Send + 'static) {
        match serde_json::to_value(edit) {
            Ok(params) => self.take_plan(method::PLAN_EDIT, params, false, done),
            Err(e) => done(Err(RpcError::Local(e.to_string()))),
        }
    }

    /// What a reading means for "seen", before the screen draws it.
    fn note_reading(&self, look: bool, same: bool, new_changes: Option<u64>) {
        if look {
            self.inner.plan_looked.store(true, Ordering::SeqCst);
        }
        if let Some(number) = new_changes {
            self.inner.plan_changes_from.store(number, Ordering::SeqCst);
        }
        // The same plan is not drawn again, so the screen does not say it again.
        let whole = self.inner.plan_whole.load(Ordering::SeqCst);
        if look && same && whole > 0 {
            self.inner.plan_whole_seen.store(whole, Ordering::SeqCst);
        }
    }

    /// Asks for a plan and keeps it, unless the answer of a later question is already there.
    fn take_plan(
        &self,
        method: &str,
        params: Value,
        look: bool,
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
                let kept = state.plan.as_deref();
                let same = kept.is_some_and(|kept| kept.same(&plan));
                let new_changes =
                    kept.is_some_and(|kept| plan.changes.iter().any(|c| !kept.changes.contains(c)));
                this.note_reading(look, same, new_changes.then_some(asked));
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
