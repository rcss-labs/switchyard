//! The plan screen (docs/api.md, "Plan").

use serde_json::Value;
use std::collections::BTreeSet;
use switchyard_proto::{Plan, PlanSource, PlanState, PlanWaitKind, StepSource};

const EVERY_KIND: &str = include_str!("fixtures/plan.json");
const VERSIONS: &str = include_str!("fixtures/plan_versions.json");

/// Read and written again it is the same: the fixture has no field that the types do not.
fn read(fixture: &str) -> Plan {
    let value: Value = serde_json::from_str(fixture).unwrap();
    let plan: Plan = serde_json::from_value(value.clone()).unwrap();
    assert_eq!(serde_json::to_value(&plan).unwrap(), value);
    plan
}

/// The apps build against these files: they show every state and source there is.
#[test]
fn the_fixtures_are_the_contract() {
    let plan = read(EVERY_KIND);
    let goals: Vec<_> = plan.groups.iter().flat_map(|g| &g.goals).collect();
    let steps: Vec<_> = goals.iter().flat_map(|g| &g.steps).collect();
    let states: BTreeSet<PlanState> = steps.iter().map(|s| s.state).collect();
    assert_eq!(states.len(), 6, "{states:?}");
    let sources: BTreeSet<StepSource> = steps.iter().map(|s| s.source).collect();
    assert_eq!(sources.len(), 9, "{sources:?}");
    let from: BTreeSet<PlanSource> = plan.groups.iter().map(|g| g.source).collect();
    assert_eq!(from.len(), 3);
    let waits: BTreeSet<PlanWaitKind> = plan.waits.iter().map(|w| w.kind).collect();
    assert_eq!(waits.len(), 3);
    assert!(steps.iter().any(|s| s.stale) && steps.iter().any(|s| s.said.is_some()));
    assert!(goals.iter().any(|g| g.hidden) && goals.iter().any(|g| g.folded));
    for goal in goals {
        let done = goal.steps.iter().filter(|s| s.state == PlanState::Done);
        assert_eq!(
            (goal.done as usize, goal.total as usize),
            (done.count(), goal.steps.len())
        );
    }

    let versions = read(VERSIONS);
    assert_eq!(versions.groups.len(), 3);
    let steps = versions
        .groups
        .iter()
        .flat_map(|g| &g.goals)
        .flat_map(|g| &g.steps);
    let agents: BTreeSet<_> = steps.clone().filter_map(|s| s.session_id.clone()).collect();
    let workers: BTreeSet<_> = steps.filter_map(|s| s.worker.clone()).collect();
    assert_eq!((agents.len(), workers.len()), (1, 12));
}
