//! The plan of the fake Core: the two fixtures of the contract, and edits enough for the tests
//! and pictures.

use super::FakeData;
use serde_json::{json, Value};
use switchyard_proto::{Plan, PlanEdit, PlanGoal, PlanGroup, PlanSource, Step};

const EVERY_STATE: &str = include_str!("../../../../../crates/core/tests/fixtures/plan.json");
const VERSIONS: &str = include_str!("../../../../../crates/core/tests/fixtures/plan_versions.json");

/// Sets a fixture as the plan, and makes the agents it names.
pub fn sample_plan(data: &mut FakeData, versions: bool) {
    let text = if versions { VERSIONS } else { EVERY_STATE };
    let plan: Plan = serde_json::from_str(text).expect("the fixture");
    let ids: Vec<String> = plan
        .groups
        .iter()
        .flat_map(|g| &g.goals)
        .flat_map(|g| g.session_ids.clone())
        .collect();
    let Some(example) = data.sessions.first().cloned() else {
        data.plan = Some(plan);
        return;
    };
    for id in ids {
        if data.sessions.iter().any(|s| s.id == id) {
            continue;
        }
        let title = plan
            .groups
            .iter()
            .flat_map(|g| &g.goals)
            .find(|g| g.session_ids.contains(&id))
            .map(|g| g.title.clone());
        let mut session = example.clone();
        session.id = id;
        session.name = title.unwrap_or_else(|| session.name.clone());
        session.source_item_id = None;
        data.sessions.push(session);
    }
    data.plan = Some(plan);
}

pub(super) fn apply(plan: &mut Plan, edit: PlanEdit) {
    let next = format!(
        "o:{}",
        plan.groups.iter().map(|g| g.goals.len() + 1).sum::<usize>() + 100
    );
    fn goals(plan: &mut Plan) -> impl Iterator<Item = &mut PlanGoal> {
        plan.groups.iter_mut().flat_map(|g| g.goals.iter_mut())
    }
    match edit {
        PlanEdit::AddGroup { title } => plan.groups.push(PlanGroup {
            id: next,
            title,
            source: PlanSource::Owner,
            goals: vec![],
        }),
        PlanEdit::AddGoal { group, title } => {
            if let Some(group) = plan.groups.iter_mut().find(|g| g.id == group) {
                group.goals.push(PlanGoal {
                    id: next,
                    title,
                    source: PlanSource::Owner,
                    session_ids: vec![],
                    done: 0,
                    total: 0,
                    steps: vec![],
                    stated_at: None,
                    hidden: false,
                    folded: false,
                });
            }
        }
        PlanEdit::Assign { session_id, goal } => {
            for g in goals(plan) {
                if g.id == goal {
                    g.session_ids.push(session_id.clone());
                }
            }
        }
        PlanEdit::Unassign { session_id } => {
            for g in goals(plan).filter(|g| g.source == PlanSource::Owner) {
                g.session_ids.retain(|s| *s != session_id);
            }
        }
        PlanEdit::Rename { id, title } => {
            for group in &mut plan.groups {
                if group.id == id {
                    group.title = title.clone();
                }
                for g in group.goals.iter_mut().filter(|g| g.id == id) {
                    g.title = title.clone();
                }
            }
        }
        PlanEdit::Hide { id } => goals(plan)
            .filter(|g| g.id == id)
            .for_each(|g| g.hidden = true),
        PlanEdit::Show { id } => goals(plan)
            .filter(|g| g.id == id)
            .for_each(|g| g.hidden = false),
        PlanEdit::Delete { id } => {
            plan.groups.retain(|g| g.id != id);
            for group in &mut plan.groups {
                group.goals.retain(|g| g.id != id);
            }
        }
        PlanEdit::Move { .. } | PlanEdit::SetStep { .. } => {}
    }
}

/// `None`: not a method of the plan.
pub(super) fn answer(
    data: &mut FakeData,
    name: &str,
    params: &Value,
) -> Option<Result<Value, (i64, String)>> {
    use switchyard_proto::{error_code, method};
    if !name.starts_with("plan.") {
        return None;
    }
    let Some(plan) = data.plan.as_mut() else {
        return Some(Err((
            error_code::METHOD_NOT_FOUND,
            "method not found".into(),
        )));
    };
    Some(match name {
        method::PLAN_GET => Ok(json!(plan)),
        method::PLAN_SEEN => {
            plan.seen_at = Some(chrono::Utc::now());
            plan.changes.clear();
            Ok(json!(plan))
        }
        method::PLAN_ASK => Ok(json!({"type": [
            Step::Paste(plan.taught_text.clone()),
            Step::Key("enter".into()),
        ]})),
        method::PLAN_EDIT => match serde_json::from_value::<PlanEdit>(params.clone()) {
            Ok(edit) => {
                apply(plan, edit);
                Ok(json!(plan))
            }
            Err(e) => Err((error_code::INVALID_PARAMS, e.to_string())),
        },
        _ => Err((error_code::METHOD_NOT_FOUND, "method not found".into())),
    })
}
