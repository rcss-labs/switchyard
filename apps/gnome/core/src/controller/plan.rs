//! `plan.*`: the plan is read while its screen is shown, after a change and after a reconnect,
//! and never otherwise. "Seen" moves when the owner leaves the screen or marks it.

use super::Controller;
use crate::error::{RpcError, RpcResult};
use serde_json::{json, Value};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use switchyard_proto::{method, PlanEdit};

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
        }
    }

    /// After a connect: the Core that is there now may keep no plan.
    pub(super) fn plan_after_connect(&self) {
        if crate::plan::supported(&self.snapshot().capabilities) {
            self.plan_changed();
            self.resend_seen();
        } else {
            self.update(|s| s.plan = None);
        }
    }

    pub fn load_plan(&self) {
        self.take_plan(method::PLAN_GET, json!({}), |_| {});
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
            done(answer.map(|plan| {
                if this.inner.plan_taken.fetch_max(asked, Ordering::SeqCst) < asked {
                    this.update(|s| s.plan = Some(Arc::new(plan)));
                }
            }));
        });
    }
}
