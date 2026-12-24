//! `plan.*`: the plan is read while its screen is shown, after a change and after a reconnect,
//! and never otherwise. "Seen" moves when the owner leaves the screen or marks it.

use super::Controller;
use crate::error::{RpcError, RpcResult};
use serde_json::{json, Value};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use switchyard_proto::{method, Plan, PlanEdit};

impl Controller {
    pub fn plan_show(&self) {
        self.inner.plan_shown.store(true, Ordering::SeqCst);
        self.load_plan();
    }

    pub fn plan_hide(&self) {
        let was = self.inner.plan_shown.swap(false, Ordering::SeqCst);
        // What was never read was not seen.
        if was && self.snapshot().plan.is_some() {
            self.mark_plan_seen();
        }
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
        } else {
            self.update(|s| s.plan = None);
        }
    }

    pub fn load_plan(&self) {
        self.take_plan(method::PLAN_GET, json!({}), |_| {});
    }

    pub fn mark_plan_seen(&self) {
        self.take_plan(method::PLAN_SEEN, json!({}), |_| {});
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
        self.request::<Plan>(method, params, move |answer| {
            done(answer.map(|plan| {
                if this.inner.plan_taken.fetch_max(asked, Ordering::SeqCst) < asked {
                    this.update(|s| s.plan = Some(Arc::new(plan)));
                }
            }));
        });
    }
}
