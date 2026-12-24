//! The plan screen (docs/api.md, "Plan"): what the agents stated and what Core sees of them, put
//! together. It shows and nothing more: nothing here holds back or checks what an agent does.

mod stated;
mod text;

use super::*;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use switchyard_proto::{
    Plan, PlanCounts, PlanGoal, PlanGroup, PlanSaid, PlanSource, PlanState, PlanStep, StatedPlan,
    StepSource,
};

#[derive(Default)]
pub(super) struct Planner {
    /// One refresh at a time: it reads the sessions and then compares with what was before.
    refreshing: Mutex<()>,
    kept: Mutex<Kept>,
    /// Something that the plan shows has changed.
    touched: AtomicBool,
    unwritten: AtomicBool,
    writing: AtomicBool,
    disk: Mutex<()>,
}

/// `plan.json`.
#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    /// By session.
    stated: BTreeMap<String, Stated>,
    /// The state each step was last seen in, and since when.
    marks: BTreeMap<String, Mark>,
}

#[derive(Clone, Serialize, Deserialize)]
struct Stated {
    plan: StatedPlan,
    at: DateTime<Utc>,
    /// What the agent says of each step, and since when it says it.
    said: BTreeMap<String, PlanSaid>,
}

#[derive(Clone, Copy, Serialize, Deserialize)]
struct Mark {
    state: PlanState,
    since: DateTime<Utc>,
}

impl Planner {
    pub(super) fn load(data_dir: &std::path::Path) -> Self {
        Self {
            kept: Mutex::new(super::own_file::read(&data_dir.join("plan.json"))),
            touched: AtomicBool::new(true),
            ..Self::default()
        }
    }

    /// Something that the plan shows has changed; it is looked at with the next turn.
    pub(super) fn touch(&self) {
        self.touched.store(true, Ordering::SeqCst);
    }
}

/// What a step is known by over time. A stated step keeps its history when it moves in the plan.
fn key(goal: &str, step: &PlanStep) -> String {
    match (&step.session_id, step.source) {
        (Some(session), StepSource::Stated) => format!("{session}\n{}", step.id),
        _ => format!("{goal}\n{}", step.id),
    }
}

fn counts(groups: &[PlanGroup]) -> PlanCounts {
    let mut counts = PlanCounts::default();
    let goals = groups.iter().flat_map(|g| &g.goals).filter(|g| !g.hidden);
    for step in goals.flat_map(|g| &g.steps) {
        *match step.state {
            PlanState::Todo => &mut counts.todo,
            PlanState::Running => &mut counts.running,
            PlanState::Waiting => &mut counts.waiting,
            PlanState::Done => &mut counts.done,
            PlanState::Failed => &mut counts.failed,
            PlanState::Skipped => &mut counts.skipped,
        } += 1;
    }
    counts
}

fn goal(id: String, title: String, source: PlanSource, session: &str) -> PlanGoal {
    PlanGoal {
        id,
        title,
        source,
        session_ids: vec![session.to_string()],
        done: 0,
        total: 0,
        steps: Vec::new(),
        stated_at: None,
        hidden: false,
        folded: false,
    }
}

/// The groups that one agent stated.
fn stated_groups(session: &Session, stated: &Stated) -> Vec<PlanGroup> {
    let id = &session.id;
    stated
        .plan
        .groups
        .iter()
        .map(|group| PlanGroup {
            id: format!("g:{id}:{}", group.id),
            title: match group.title.as_str() {
                "" => text::cut(&session.name, stated::TITLE),
                title => title.to_string(),
            },
            source: PlanSource::Stated,
            goals: group
                .goals
                .iter()
                .map(|g| {
                    let key = format!("s:{id}:{}", g.id);
                    let mut goal = goal(key, g.title.clone(), PlanSource::Stated, id);
                    goal.stated_at = Some(stated.at);
                    goal.steps = g
                        .steps
                        .iter()
                        .map(|s| PlanStep {
                            id: s.id.clone(),
                            title: s.title.clone(),
                            state: s.state,
                            source: StepSource::Stated,
                            session_id: Some(id.clone()),
                            worker: None,
                            by: s.by.clone(),
                            since: None,
                            waiting_for: s.waiting_for.clone(),
                            note: s.note.clone(),
                            said: None,
                            stale: false,
                            link: None,
                        })
                        .collect();
                    goal
                })
                .collect(),
        })
        .collect()
}

fn refused(path: String, reason: String) -> RpcError {
    RpcError {
        code: switchyard_proto::error_code::INVALID_PARAMS,
        message: match path.as_str() {
            "" => format!("the plan does not fit: {reason}"),
            path => format!("the plan does not fit at {path}: {reason}"),
        },
        data: Some(json!({"path": path, "reason": reason})),
    }
}

impl Engine {
    fn plan_file(&self) -> PathBuf {
        self.cfg.data_dir.join("plan.json")
    }

    /// The plan as it stands, compared with how it stood.
    fn plan_refresh(&self) -> Result<Plan, RpcError> {
        let _one = self.plan.refreshing.lock().unwrap();
        let mut sessions = self.store.list_sessions().map_err(store_err)?;
        sessions.sort_by(|a, b| (a.created_at, &a.id).cmp(&(b.created_at, &b.id)));
        let now = self.now();
        let mut kept = self.plan.kept.lock().unwrap();
        let mut groups: Vec<PlanGroup> = sessions
            .iter()
            .filter_map(|s| Some(stated_groups(s, kept.stated.get(&s.id)?)))
            .flatten()
            .collect();

        let mut marks = BTreeMap::new();
        for goal in groups.iter_mut().flat_map(|g| &mut g.goals) {
            for step in &mut goal.steps {
                let key = key(&goal.id, step);
                let mark = match kept.marks.get(&key) {
                    Some(mark) if mark.state == step.state => *mark,
                    _ => Mark {
                        state: step.state,
                        since: now,
                    },
                };
                step.since = Some(mark.since);
                marks.insert(key, mark);
            }
            let done = goal.steps.iter().filter(|s| s.state == PlanState::Done);
            goal.done = done.count() as u32;
            goal.total = goal.steps.len() as u32;
        }
        let moved = marks.len() != kept.marks.len()
            || marks.iter().any(|(key, mark)| {
                kept.marks.get(key).map(|m| (m.state, m.since)) != Some((mark.state, mark.since))
            });
        kept.marks = marks;
        drop(kept);
        if moved {
            self.plan_keep();
        }
        Ok(Plan {
            counts: counts(&groups),
            groups,
            ..Plan::default()
        })
    }

    pub(super) fn plan_get(&self) -> ApiResult {
        to_value(&self.plan_refresh()?)
    }

    pub(super) fn plan_report(&self, p: switchyard_proto::PlanReport) -> ApiResult {
        self.session(&p.session_id)?;
        let plan = stated::read(&p.plan).map_err(|(path, reason)| refused(path, reason))?;
        let now = self.now();
        let steps: Vec<_> = plan
            .groups
            .iter()
            .flat_map(|g| &g.goals)
            .flat_map(|g| &g.steps)
            .collect();
        let count = steps.len() as u32;
        {
            let mut kept = self.plan.kept.lock().unwrap();
            let before = kept.stated.remove(&p.session_id);
            let said = steps
                .iter()
                .map(|step| {
                    let was = before.as_ref().and_then(|b| b.said.get(&step.id));
                    let said = was.filter(|w| w.state == step.state).cloned();
                    let said = said.unwrap_or(PlanSaid {
                        state: step.state,
                        at: now,
                    });
                    (step.id.clone(), said)
                })
                .collect();
            let stated = Stated {
                plan,
                at: now,
                said,
            };
            kept.stated.insert(p.session_id, stated);
        }
        self.plan_keep();
        self.plan_refresh()?;
        to_value(&switchyard_proto::PlanReported { steps: count })
    }

    pub(super) fn plan_step(&self, p: switchyard_proto::PlanStepSet) -> ApiResult {
        self.session(&p.session_id)?;
        let optional = |value: &Option<String>, path: &str, most| match value {
            Some(given) if !text::plain(given).is_empty() => {
                stated::said(&Value::from(given.as_str()), path, most).map(Some)
            }
            _ => Ok(None),
        };
        let note = optional(&p.note, "note", stated::NOTE);
        let note = note.map_err(|(path, reason)| refused(path, reason))?;
        let waiting_for = optional(&p.waiting_for, "waiting_for", stated::TITLE);
        let waiting_for = waiting_for.map_err(|(path, reason)| refused(path, reason))?;
        let now = self.now();
        {
            let mut kept = self.plan.kept.lock().unwrap();
            let stated = kept.stated.get_mut(&p.session_id);
            let stated = stated.ok_or_else(|| not_found("step"))?;
            let goals = stated.plan.groups.iter_mut().flat_map(|g| &mut g.goals);
            let step = goals.flat_map(|g| &mut g.steps).find(|s| s.id == p.id);
            let step = step.ok_or_else(|| not_found("step"))?;
            if step.state != p.state {
                let said = PlanSaid {
                    state: p.state,
                    at: now,
                };
                stated.said.insert(p.id.clone(), said);
                step.state = p.state;
                step.waiting_for = None;
            }
            step.note = note.or(step.note.take());
            if p.state == PlanState::Waiting {
                step.waiting_for = waiting_for.or(step.waiting_for.take());
            }
            stated.at = now;
        }
        self.plan_keep();
        self.plan_refresh()?;
        empty()
    }

    /// What Core holds of one agent's plan, for `yard plan show`.
    pub(super) fn plan_show(&self, session: &str) -> ApiResult {
        self.session(session)?;
        let kept = self.plan.kept.lock().unwrap();
        let plan = kept.stated.get(session).map(|s| &s.plan);
        Ok(json!({ "plan": plan }))
    }

    /// Writes `plan.json` off the path of the caller.
    fn plan_keep(&self) {
        self.plan.unwritten.store(true, Ordering::SeqCst);
        if self.plan.writing.swap(true, Ordering::SeqCst) {
            return;
        }
        let engine = self.arc();
        tokio::task::spawn_blocking(move || loop {
            engine.plan_write();
            engine.plan.writing.store(false, Ordering::SeqCst);
            // What changed while it was written.
            if !engine.plan.unwritten.load(Ordering::SeqCst)
                || engine.plan.writing.swap(true, Ordering::SeqCst)
            {
                return;
            }
        });
    }

    fn plan_write(&self) {
        let _one = self.plan.disk.lock().unwrap();
        if !self.plan.unwritten.swap(false, Ordering::SeqCst) {
            return;
        }
        let kept = self.plan.kept.lock().unwrap().clone();
        let written = serde_json::to_vec(&kept)
            .map_err(std::io::Error::from)
            .and_then(|text| super::own_file::write(&self.plan_file(), &text));
        if let Err(e) = written {
            tracing::warn!("the plan is not kept: {e}");
        }
    }

    /// Everything that is not written yet, before Core ends.
    pub(super) fn plan_flush(&self) {
        self.plan_write();
    }
}
