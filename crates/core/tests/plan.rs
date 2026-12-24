//! The plan screen (docs/api.md, "Plan").

mod common;

use common::direct::*;
use serde_json::{json, Value};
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

// ----- through Core -----

async fn agent(rig: &mut Rig) -> String {
    id_of(&rig.scratch(json!({})).await)
}

/// One group, one goal with these steps of (id, state).
fn stated(steps: &[(&str, &str)]) -> Value {
    let steps: Vec<Value> = steps
        .iter()
        .map(|(id, state)| json!({"id": id, "title": format!("Step {id}"), "state": state}))
        .collect();
    json!({"groups": [{"id": "4.14", "title": "Version 4.14", "goals": [
        {"id": "upload", "title": "Upload in parts", "steps": steps}]}]})
}

async fn report(rig: &mut Rig, id: &str, plan: Value) -> Value {
    rig.ok("plan.report", json!({"session_id": id, "plan": plan}))
        .await
}

async fn get(rig: &mut Rig) -> Value {
    rig.ok("plan.get", Value::Null).await
}

/// The group with this title.
fn group<'a>(plan: &'a Value, title: &str) -> &'a Value {
    let groups = plan["groups"].as_array().unwrap();
    groups
        .iter()
        .find(|g| g["title"] == title)
        .unwrap_or_else(|| panic!("no group {title}: {plan}"))
}

fn steps_of(plan: &Value, title: &str) -> Vec<Value> {
    group(plan, title)["goals"][0]["steps"]
        .as_array()
        .unwrap()
        .clone()
}

fn step<'a>(plan: &'a Value, id: &str) -> &'a Value {
    let goals = plan["groups"].as_array().unwrap().iter();
    let mut steps = goals
        .flat_map(|g| g["goals"].as_array().unwrap())
        .flat_map(|g| g["steps"].as_array().unwrap());
    steps
        .find(|s| s["id"] == id)
        .unwrap_or_else(|| panic!("no step {id}: {plan}"))
}

fn later(rig: &Rig, seconds: i64) {
    rig.cfg
        .clock_ahead
        .fetch_add(seconds, std::sync::atomic::Ordering::SeqCst);
}

#[tokio::test]
async fn a_stated_plan_replaces_the_earlier_one_of_that_agent() {
    let mut rig = rig().await;
    let ping = rig.ok("system.ping", Value::Null).await;
    let capabilities = ping["capabilities"].as_array().unwrap();
    assert!(capabilities.contains(&json!("plan")));
    let (first, other) = (agent(&mut rig).await, agent(&mut rig).await);
    let said = report(&mut rig, &first, stated(&[("a", "done"), ("b", "running")])).await;
    assert_eq!(said, json!({"steps": 2}));
    // A plan without groups is one group named after the agent.
    let bare = json!({"goals": [{"id": "g", "title": "Certificates", "steps":
        [{"id": "c", "title": "Read", "state": "todo"}]}]});
    report(&mut rig, &other, bare).await;
    let name = rig.session(&other).await["name"]
        .as_str()
        .unwrap()
        .to_string();

    let plan = get(&mut rig).await;
    let goal = &group(&plan, "Version 4.14")["goals"][0];
    assert_eq!(goal["title"], "Upload in parts");
    assert_eq!(goal["source"], "stated");
    assert_eq!(goal["session_ids"], json!([first]));
    assert_eq!((&goal["done"], &goal["total"]), (&json!(1), &json!(2)));
    assert!(goal["stated_at"].is_string(), "{goal}");
    assert_eq!(step(&plan, "b")["source"], "stated");
    assert_eq!(group(&plan, &name)["goals"][0]["title"], "Certificates");
    assert_eq!(plan["counts"]["done"], 1);

    report(&mut rig, &first, stated(&[("z", "todo")])).await;
    let plan = get(&mut rig).await;
    let ids: Vec<Value> = steps_of(&plan, "Version 4.14")
        .iter()
        .map(|s| s["id"].clone())
        .collect();
    assert_eq!(ids, [json!("z")]);
    assert_eq!(steps_of(&plan, &name).len(), 1, "the other agent's stays");

    // What the agent reads back is its own plan, and it stays over a restart.
    let own = rig.ok("plan.show", json!({"session_id": first})).await;
    assert_eq!(own["plan"]["groups"][0]["goals"][0]["steps"][0]["id"], "z");
    rig.stop_core().await;
    rig.start_core().await;
    assert_eq!(steps_of(&get(&mut rig).await, "Version 4.14")[0]["id"], "z");
}

#[tokio::test]
async fn a_plan_over_its_limits_is_refused_with_the_place() {
    let mut rig = rig().await;
    let id = agent(&mut rig).await;
    report(&mut rig, &id, stated(&[("kept", "todo")])).await;
    let with = |change: &dyn Fn(&mut Value)| {
        let mut plan = stated(&[("a", "todo"), ("b", "todo")]);
        change(&mut plan["groups"][0]["goals"][0]["steps"]);
        plan
    };
    let at = "groups[0].goals[0].steps";
    let cases = [
        (
            with(&|s| s[1]["title"] = json!("x".repeat(201))),
            format!("{at}[1].title"),
        ),
        (
            with(&|s| s[0]["state"] = json!("finished")),
            format!("{at}[0].state"),
        ),
        (with(&|s| s[1]["id"] = json!("a")), format!("{at}[1].id")),
        (
            with(&|s| s[0]["note"] = json!("x".repeat(501))),
            format!("{at}[0].note"),
        ),
        (
            with(&|s| s[0]["title"] = json!(7)),
            format!("{at}[0].title"),
        ),
        (
            with(&|s| {
                *s = json!((0..2001)
                    .map(|n| json!({"id": n.to_string(), "title": "t", "state": "todo"}))
                    .collect::<Vec<_>>())
            }),
            format!("{at}[2000]"),
        ),
        (json!({"groups": "all"}), "groups".to_string()),
        (json!(["a"]), String::new()),
        (
            with(&|s| s[0]["pad"] = json!("x".repeat(256 * 1024))),
            String::new(),
        ),
    ];
    for (plan, path) in cases {
        let answer = rig
            .client
            .call(1, "plan.report", json!({"session_id": id, "plan": plan}))
            .await;
        assert_eq!(answer["error"]["code"], -32602, "{path}: {answer}");
        assert_eq!(answer["error"]["data"]["path"], json!(path), "{answer}");
        assert!(answer["error"]["data"]["reason"].is_string(), "{answer}");
    }
    assert_eq!(
        steps_of(&get(&mut rig).await, "Version 4.14")[0]["id"],
        "kept"
    );
    let gone = rig
        .err(
            "plan.report",
            json!({"session_id": "nobody", "plan": stated(&[])}),
        )
        .await;
    assert_eq!(gone.0, -32001);
}

#[tokio::test]
async fn a_step_keeps_its_history_by_its_id() {
    let mut rig = rig().await;
    let id = agent(&mut rig).await;
    report(&mut rig, &id, stated(&[("a", "running"), ("b", "running")])).await;
    let began = step(&get(&mut rig).await, "a")["since"].clone();
    assert!(began.is_string());
    later(&rig, 600);
    // Another place and another title: it is the same step.
    let mut again = stated(&[("b", "done"), ("a", "running")]);
    again["groups"][0]["goals"][0]["id"] = json!("renamed");
    again["groups"][0]["goals"][0]["steps"][1]["title"] = json!("Other words");
    report(&mut rig, &id, again).await;
    let plan = get(&mut rig).await;
    assert_eq!(step(&plan, "a")["since"], began);
    assert_ne!(step(&plan, "b")["since"], began);

    // One step alone, as `yard plan step` says it.
    later(&rig, 600);
    let set = json!({"session_id": id, "id": "a", "state": "waiting", "waiting_for": "you",
        "note": "Which bucket?"});
    rig.ok("plan.step", set).await;
    let plan = get(&mut rig).await;
    let a = step(&plan, "a");
    assert_eq!(
        (&a["state"], &a["waiting_for"], &a["note"]),
        (&json!("waiting"), &json!("you"), &json!("Which bucket?"))
    );
    assert_ne!(a["since"], began);
    let unknown = json!({"session_id": id, "id": "nothing", "state": "done"});
    assert_eq!(rig.err("plan.step", unknown).await.0, -32001);
}

#[tokio::test]
async fn texts_are_plain_and_cut() {
    let mut rig = rig().await;
    let id = agent(&mut rig).await;
    let mut plan = stated(&[("a", "todo")]);
    plan["groups"][0]["title"] = json!("Version\n4.14");
    plan["groups"][0]["goals"][0]["steps"][0]["title"] =
        json!("  <b>**bold**</b>\u{1b}[31m\nגרסה ");
    report(&mut rig, &id, plan).await;
    let plan = get(&mut rig).await;
    assert_eq!(
        steps_of(&plan, "Version 4.14")[0]["title"],
        "<b>**bold**</b> [31m גרסה"
    );
}
