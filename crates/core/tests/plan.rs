//! The plan screen (docs/api.md, "Plan").

mod common;

use common::direct::*;
use common::Client;
use serde_json::{json, Value};
use std::collections::BTreeSet;
use switchyard_proto::{
    Plan, PlanLinkKind, PlanSource, PlanState, PlanWaitKind, SessionState, StepSource,
};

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
    // Every step of a goal that is not hidden is in exactly one count.
    let shown = goals.iter().filter(|g| !g.hidden).flat_map(|g| &g.steps);
    let shown: Vec<_> = shown.collect();
    let c = plan.counts;
    let sum = c.done + c.running + c.waiting + c.failed + c.todo + c.skipped + c.stale;
    assert_eq!(sum as usize, shown.len());
    assert_eq!(c.stale as usize, shown.iter().filter(|s| s.stale).count());
    // What is opened in a browser says where.
    for step in &shown {
        if let Some(link) = step.link.as_ref().filter(|l| l.kind != PlanLinkKind::Tag) {
            assert!(link.url.is_some(), "{link:?}");
        }
    }
    let pulls = plan.waits.iter().filter(|w| w.kind == PlanWaitKind::Pull);
    assert!(pulls.clone().count() > 0 && pulls.into_iter().all(|w| w.url.is_some()));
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
            with(&|s| s[0]["pad"] = json!("x".repeat(1_000_000))),
            format!("{at}[0]"),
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

// ----- what Core sees by itself -----

async fn tool(rig: &mut Rig, id: &str, name: &str, input: Value) {
    let done = json!({"tool_name": name, "tool_input": input, "tool_response": {}});
    rig.event(id, "PostToolUse", done).await;
}

/// The goal of this agent.
fn goal_of<'a>(plan: &'a Value, id: &str) -> &'a Value {
    let groups = plan["groups"].as_array().unwrap().iter();
    let mut goals = groups.flat_map(|g| g["goals"].as_array().unwrap());
    goals
        .find(|g| g["session_ids"] == json!([id]))
        .unwrap_or_else(|| panic!("no goal of {id}: {plan}"))
}

fn titles(goal: &Value) -> Vec<(String, String)> {
    goal["steps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| {
            let text = |field: &str| s[field].as_str().unwrap().to_string();
            (text("title"), text("state"))
        })
        .collect()
}

fn pairs(of: &[(&str, &str)]) -> Vec<(String, String)> {
    of.iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect()
}

#[tokio::test]
async fn an_agent_without_a_plan_is_one_goal_with_its_step_list() {
    let mut rig = rig().await;
    let id = agent(&mut rig).await;
    rig.event(&id, "UserPromptSubmit", json!({"prompt": "go"}))
        .await;
    let todos = json!({"todos": [
        {"content": "Read", "status": "completed"},
        {"content": "Write", "status": "in_progress"},
        {"content": "Test", "status": "pending"}]});
    tool(&mut rig, &id, "TodoWrite", todos).await;
    let name = rig.session(&id).await["name"].as_str().unwrap().to_string();

    let plan = get(&mut rig).await;
    let goal = goal_of(&plan, &id);
    assert_eq!(
        (&goal["title"], &goal["source"]),
        (&json!(name), &json!("project"))
    );
    assert!(goal.get("stated_at").is_none(), "{goal}");
    assert_eq!(
        titles(goal),
        pairs(&[("Read", "done"), ("Write", "running"), ("Test", "todo")])
    );
    assert_eq!(goal["steps"][1]["source"], "list");
    assert_eq!(plan["groups"][0]["source"], "project");
    let since = goal["steps"][0]["since"].clone();
    later(&rig, 600);

    // The agent waits for the owner: nothing is shown as running.
    rig.event(&id, "Stop", json!({})).await;
    let plan = get(&mut rig).await;
    let goal = goal_of(&plan, &id);
    assert_eq!(goal["steps"][1]["state"], "waiting", "{goal}");
    assert_eq!(goal["steps"][1]["waiting_for"], "you");
    assert_eq!(goal["steps"][0]["since"], since);
}

#[tokio::test]
async fn an_agent_without_a_list_is_one_step() {
    let mut rig = rig().await;
    let id = agent(&mut rig).await;
    rig.event(&id, "UserPromptSubmit", json!({"prompt": "go"}))
        .await;
    tool(&mut rig, &id, "Bash", json!({"command": "cargo test"})).await;
    let plan = get(&mut rig).await;
    let goal = goal_of(&plan, &id);
    assert_eq!(titles(goal), pairs(&[("The agent's work", "running")]));
    let step = &goal["steps"][0];
    assert_eq!(step["source"], "session");
    assert_eq!(step["note"], "Runs: cargo test");
    assert_eq!(step["session_id"], json!(id));
}

/// Made-up logs in a Claude home: one subagent at work, two that ended, one of them badly.
fn subagents(home: &std::path::Path, id: &str) {
    let now = chrono::Utc::now().to_rfc3339();
    let project = home.join(".claude/projects/fake");
    let folder = project.join(id).join("subagents");
    std::fs::create_dir_all(&folder).unwrap();
    let asked = |text: &str| {
        json!({"type": "user", "timestamp": now, "message": {"content": text}}).to_string() + "\n"
    };
    let mut main = asked("the job");
    for (n, title, over) in [
        (1, "update the callers", None),
        (2, "read the docs", Some(false)),
        (3, "try the old way", Some(true)),
    ] {
        std::fs::write(folder.join(format!("agent-a{n}.jsonl")), asked("a part")).unwrap();
        let meta = json!({"description": title, "agentType": "general-purpose",
            "toolUseId": format!("t{n}")});
        std::fs::write(
            folder.join(format!("agent-a{n}.meta.json")),
            meta.to_string(),
        )
        .unwrap();
        let call = json!({"type": "assistant", "timestamp": now, "message": {"content": [
            {"type": "tool_use", "id": format!("t{n}"), "name": "Agent",
             "input": {"description": title}}]}});
        main += &(call.to_string() + "\n");
        if let Some(failed) = over {
            let status = if failed { "failed" } else { "completed" };
            let told = format!(
                "<task-notification><task-id>a{n}</task-id><status>{status}</status>\
                 </task-notification>"
            );
            main += &asked(&told);
        }
    }
    std::fs::write(project.join(format!("{id}.jsonl")), main).unwrap();
}

#[tokio::test]
async fn subagents_of_the_present_run_are_steps_and_ended_ones_fold() {
    let mut rig = rig().await;
    let id = id_of(&rig.scratch(json!({"first_prompt": "x"})).await);
    let _yard = rig.yard(&id).await;
    rig.wait_terminal(&id, "elsewhere").await;
    subagents(&rig.cfg.home, &id);
    // They are read while the screen is open, so they come with a later look.
    let mut plan = get(&mut rig).await;
    for _ in 0..100 {
        if plan.to_string().contains("Subagent: ") {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        plan = get(&mut rig).await;
    }
    let goal = goal_of(&plan, &id);
    assert_eq!(
        titles(goal)[1..],
        pairs(&[
            ("Subagent: update the callers", "running"),
            ("2 subagents finished, 1 failed", "done"),
        ])
    );
    let running = &goal["steps"][1];
    assert_eq!(
        (&running["source"], &running["worker"]),
        (&json!("worker"), &json!("a1"))
    );
    assert_eq!(running["by"], "update the callers");
}

#[tokio::test]
async fn a_get_that_does_not_look_reads_nothing() {
    let mut rig = rig().await;
    let id = id_of(&rig.scratch(json!({"first_prompt": "x"})).await);
    let _yard = rig.yard(&id).await;
    rig.wait_terminal(&id, "elsewhere").await;
    subagents(&rig.cfg.home, &id);
    // What the apps ask for their mark while the screen is closed.
    for _ in 0..5 {
        let plan = rig.ok("plan.get", json!({"look": false})).await;
        assert!(!plan.to_string().contains("Subagent: "), "{plan}");
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    for _ in 0..100 {
        if get(&mut rig).await.to_string().contains("Subagent: ") {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    panic!("never read");
}

#[tokio::test]
async fn nothing_to_come_is_invented() {
    let mut rig = rig().await;
    let id = agent(&mut rig).await;
    rig.event(&id, "UserPromptSubmit", json!({"prompt": "go"}))
        .await;
    let plan = get(&mut rig).await;
    assert_eq!(titles(goal_of(&plan, &id)).len(), 1, "{plan}");
    assert_eq!(plan["counts"]["todo"], 0, "{plan}");
    let words = plan["groups"].to_string();
    for invented in ["Merge", "Tag", "Release", "Pull request"] {
        assert!(!words.contains(invented), "{invented}: {plan}");
    }
}

// ----- what is observed wins over what is said -----

#[tokio::test]
async fn a_running_step_of_an_agent_that_waits_is_stale() {
    let mut rig = rig().await;
    let id = agent(&mut rig).await;
    rig.event(&id, "UserPromptSubmit", json!({"prompt": "go"}))
        .await;
    report(&mut rig, &id, stated(&[("a", "running"), ("b", "done")])).await;
    let plan = get(&mut rig).await;
    assert!(step(&plan, "a").get("stale").is_none(), "{plan}");
    assert!(step(&plan, "a").get("said").is_none(), "{plan}");

    rig.event(&id, "Stop", json!({})).await;
    let plan = get(&mut rig).await;
    let a = step(&plan, "a");
    assert_eq!(
        (&a["stale"], &a["state"]),
        (&json!(true), &json!("running")),
        "{a}"
    );
    assert_eq!(a["said"]["state"], "running");
    assert!(a["said"]["at"].is_string(), "{a}");
    // What is over is not doubted.
    assert!(step(&plan, "b").get("stale").is_none(), "{plan}");
}

#[tokio::test]
async fn a_step_takes_its_state_from_the_subagent_that_does_it() {
    let mut rig = rig().await;
    let id = id_of(&rig.scratch(json!({"first_prompt": "x"})).await);
    let _yard = rig.yard(&id).await;
    rig.wait_terminal(&id, "elsewhere").await;
    subagents(&rig.cfg.home, &id);
    let mut plan = stated(&[("callers", "todo"), ("old", "running"), ("docs", "running")]);
    let steps = &mut plan["groups"][0]["goals"][0]["steps"];
    steps[0]["by"] = json!("Update the callers");
    steps[1]["by"] = json!("try the old way");
    steps[2]["by"] = json!("read the docs");
    report(&mut rig, &id, plan).await;
    let mut plan = get(&mut rig).await;
    for _ in 0..100 {
        if step(&plan, "old")["state"] == "failed" {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        plan = get(&mut rig).await;
    }
    let old = step(&plan, "old");
    assert_eq!(
        (&old["state"], &old["source"]),
        (&json!("failed"), &json!("worker")),
        "{plan}"
    );
    assert_eq!(old["said"]["state"], "running");
    assert_eq!(old["worker"], "a3");
    assert_eq!(step(&plan, "docs")["state"], "done", "{plan}");
    // A step still to come is not the earlier work of a subagent of that name.
    assert_eq!(step(&plan, "callers")["state"], "todo", "{plan}");
}

// ----- changes and seen -----

async fn listener(rig: &Rig) -> Client {
    let mut client = Client::connect(&rig.cfg.socket_path).await;
    client.call(1, "events.subscribe", Value::Null).await;
    client
}

/// The next `plan_changed`, waited for long.
async fn told(listener: &mut Client) {
    let wait = std::time::Duration::from_secs(20);
    loop {
        let line = tokio::time::timeout(wait, listener.recv_forever()).await;
        let line = line.expect("no plan_changed").expect("Core went away");
        if line["params"]["type"] == "plan_changed" {
            return;
        }
    }
}

async fn set(rig: &mut Rig, id: &str, step: &str, state: &str) {
    let change = json!({"session_id": id, "id": step, "state": state});
    rig.ok("plan.step", change).await;
}

/// The changes as (step, from, to).
fn changed(plan: &Value) -> Vec<(String, String, String)> {
    let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
    plan["changes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| (text(&c["step"]), text(&c["from"]), text(&c["to"])))
        .collect()
}

fn change(step: &str, from: &str, to: &str) -> (String, String, String) {
    (step.into(), from.into(), to.into())
}

#[tokio::test]
async fn changes_since_seen_are_listed_newest_first() {
    let mut rig = rig().await;
    let id = agent(&mut rig).await;
    report(&mut rig, &id, stated(&[("a", "todo"), ("b", "todo")])).await;
    assert_eq!(changed(&get(&mut rig).await), []);
    later(&rig, 10);
    set(&mut rig, &id, "a", "done").await;
    later(&rig, 10);
    set(&mut rig, &id, "b", "failed").await;
    let plan = get(&mut rig).await;
    let newest = [change("b", "todo", "failed"), change("a", "todo", "done")];
    assert_eq!(changed(&plan), newest);
    let first = &plan["changes"][0];
    assert_eq!(first["group"], plan["groups"][0]["id"]);
    assert_eq!(first["goal"], plan["groups"][0]["goals"][0]["id"]);
    assert!(
        first["title"].is_string() && first["at"].is_string(),
        "{first}"
    );

    // A new step is a change when it is already done; of a new goal only what needs a look is.
    later(&rig, 10);
    let steps = [("a", "done"), ("b", "failed"), ("c", "done")];
    let mut more = stated(&steps);
    let goals = more["groups"][0]["goals"].as_array_mut().unwrap();
    goals.push(json!({"id": "certs", "title": "Certificates", "steps": [
        {"id": "d", "title": "Read", "state": "done"},
        {"id": "e", "title": "Renew", "state": "waiting"}]}));
    report(&mut rig, &id, more).await;
    let plan = get(&mut rig).await;
    let mut new = changed(&plan)[..2].to_vec();
    new.sort();
    assert_eq!(new, [change("c", "", "done"), change("e", "", "waiting")]);
    assert_eq!(changed(&plan).len(), 4, "{plan}");
}

#[tokio::test]
async fn seen_is_one_moment_for_all_clients() {
    let mut rig = rig().await;
    let id = agent(&mut rig).await;
    report(&mut rig, &id, stated(&[("a", "todo")])).await;
    set(&mut rig, &id, "a", "done").await;
    assert!(get(&mut rig).await.get("seen_at").is_none());
    later(&rig, 10);
    let mut other = listener(&rig).await;
    let seen = rig.ok("plan.seen", json!({})).await;
    assert_eq!(changed(&seen), []);
    assert!(seen["seen_at"].is_string(), "{seen}");
    // The other app is told, and reads the same moment.
    told(&mut other).await;

    // It outlives Core.
    rig.stop_core().await;
    rig.start_core().await;
    let plan = get(&mut rig).await;
    assert_eq!(plan["seen_at"], seen["seen_at"]);
    assert_eq!(changed(&plan), []);
    later(&rig, 10);
    set(&mut rig, &id, "a", "failed").await;
    assert_eq!(
        changed(&get(&mut rig).await),
        [change("a", "done", "failed")]
    );
}

#[tokio::test]
async fn the_log_keeps_thirty_days() {
    let mut rig = rig().await;
    let id = agent(&mut rig).await;
    report(&mut rig, &id, stated(&[("a", "todo")])).await;
    set(&mut rig, &id, "a", "done").await;
    rig.stop_core().await;
    rig.start_core().await;
    // Kept over a restart.
    assert_eq!(changed(&get(&mut rig).await), [change("a", "todo", "done")]);
    later(&rig, 31 * 24 * 3600);
    set(&mut rig, &id, "a", "failed").await;
    assert_eq!(
        changed(&get(&mut rig).await),
        [change("a", "done", "failed")]
    );
}

#[tokio::test]
async fn a_change_of_an_agent_tells_the_apps() {
    let mut rig = rig().await;
    let id = agent(&mut rig).await;
    rig.event(&id, "UserPromptSubmit", json!({"prompt": "go"}))
        .await;
    let mut app = listener(&rig).await;
    // It stops and waits: nobody asked for the plan, and the apps hear of it.
    rig.event(&id, "Stop", json!({})).await;
    told(&mut app).await;
}

// ----- what the owner added -----

async fn edit(rig: &mut Rig, op: Value) -> Value {
    rig.ok("plan.edit", op).await
}

fn goal_titled<'a>(plan: &'a Value, title: &str) -> &'a Value {
    let goals = plan["groups"].as_array().unwrap().iter();
    let mut goals = goals.flat_map(|g| g["goals"].as_array().unwrap());
    goals
        .find(|g| g["title"] == title)
        .unwrap_or_else(|| panic!("no goal {title}: {plan}"))
}

/// An owner's group "Q3" with a goal "Uploads"; answers their ids.
async fn owners_goal(rig: &mut Rig) -> (String, String) {
    let plan = edit(rig, json!({"op": "add_group", "title": "Q3"})).await;
    let group_id = group(&plan, "Q3")["id"].as_str().unwrap().to_string();
    let add = json!({"op": "add_goal", "group": group_id, "title": "Uploads"});
    let plan = edit(rig, add).await;
    let goal_id = goal_titled(&plan, "Uploads")["id"].as_str().unwrap();
    (group_id, goal_id.to_string())
}

#[tokio::test]
async fn an_agent_assigned_to_a_goal_counts_there() {
    let mut rig = rig().await;
    let (first, other) = (agent(&mut rig).await, agent(&mut rig).await);
    report(&mut rig, &first, stated(&[("a", "done"), ("b", "todo")])).await;
    report(&mut rig, &other, stated(&[("a", "running")])).await;
    let (_, uploads) = owners_goal(&mut rig).await;
    for id in [&first, &other] {
        let op = json!({"op": "assign", "session_id": id, "goal": uploads});
        edit(&mut rig, op).await;
    }
    let plan = get(&mut rig).await;
    let goal = goal_titled(&plan, "Uploads");
    assert_eq!(goal["source"], "owner");
    assert_eq!(goal["session_ids"], json!([first, other]));
    assert_eq!((&goal["done"], &goal["total"]), (&json!(1), &json!(3)));
    // Their own goals are this one now; steps of the same id stay apart.
    assert_eq!(plan["groups"].as_array().unwrap().len(), 1, "{plan}");
    let ids: BTreeSet<&str> = goal["steps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids.len(), 3, "{goal}");

    // The owner's word on a step, and taking it back.
    let b = format!("{first}:b");
    let set = json!({"op": "set_step", "goal": uploads, "step": b, "state": "done"});
    let plan = edit(&mut rig, set).await;
    let said = step(&plan, &b);
    assert_eq!(
        (&said["state"], &said["source"]),
        (&json!("done"), &json!("owner")),
        "{said}"
    );
    assert_eq!(said["note"], "set by you");
    let back = json!({"op": "set_step", "goal": uploads, "step": b, "state": null});
    assert_eq!(step(&edit(&mut rig, back).await, &b)["state"], "todo");

    // Kept over a restart, and undone.
    rig.stop_core().await;
    rig.start_core().await;
    let plan = get(&mut rig).await;
    assert_eq!(goal_titled(&plan, "Uploads")["total"], 3, "{plan}");
    let plan = edit(&mut rig, json!({"op": "unassign", "session_id": first})).await;
    assert_eq!(goal_titled(&plan, "Uploads")["total"], 1);
    assert_eq!(goal_titled(&plan, "Upload in parts")["total"], 2);
}

#[tokio::test]
async fn the_owner_renames_moves_orders_and_hides() {
    let mut rig = rig().await;
    let id = agent(&mut rig).await;
    report(&mut rig, &id, stated(&[("a", "todo")])).await;
    let (group_id, uploads) = owners_goal(&mut rig).await;
    let plan = get(&mut rig).await;
    let upload = goal_titled(&plan, "Upload in parts")["id"].clone();

    let rename = json!({"op": "rename", "id": upload, "title": "Big\nfiles"});
    let plan = edit(&mut rig, rename).await;
    assert_eq!(goal_titled(&plan, "Big files")["id"], upload);
    let into = json!({"op": "move", "id": upload, "group": group_id, "before": uploads});
    let plan = edit(&mut rig, into).await;
    let titles: Vec<&str> = group(&plan, "Q3")["goals"]
        .as_array()
        .unwrap()
        .iter()
        .map(|g| g["title"].as_str().unwrap())
        .collect();
    assert_eq!(titles, ["Big files", "Uploads"], "{plan}");
    assert_eq!(plan["groups"].as_array().unwrap().len(), 1, "{plan}");

    assert_eq!(plan["counts"]["todo"], 1);
    let plan = edit(&mut rig, json!({"op": "hide", "id": upload})).await;
    assert_eq!(goal_titled(&plan, "Big files")["hidden"], true);
    assert_eq!(plan["counts"]["todo"], 0);
    let plan = edit(&mut rig, json!({"op": "show", "id": upload})).await;
    assert!(goal_titled(&plan, "Big files").get("hidden").is_none());

    let (code, _) = rig
        .err(
            "plan.edit",
            json!({"op": "rename", "id": "o:99", "title": "x"}),
        )
        .await;
    assert_eq!(code, -32001);
    let (code, _) = rig
        .err("plan.edit", json!({"op": "add_group", "title": "  "}))
        .await;
    assert_eq!(code, -32602);
}

#[tokio::test]
async fn only_the_owners_own_goals_can_be_deleted() {
    let mut rig = rig().await;
    let id = agent(&mut rig).await;
    report(&mut rig, &id, stated(&[("a", "todo")])).await;
    let (group_id, uploads) = owners_goal(&mut rig).await;
    let plan = get(&mut rig).await;
    let theirs = goal_titled(&plan, "Upload in parts")["id"].clone();
    let (code, _) = rig
        .err("plan.edit", json!({"op": "delete", "id": theirs}))
        .await;
    assert_eq!(code, -32005);

    let assign = json!({"op": "assign", "session_id": id, "goal": uploads});
    edit(&mut rig, assign).await;
    // The group goes with its goal, and the agent is on its own again.
    let plan = edit(&mut rig, json!({"op": "delete", "id": group_id})).await;
    assert_eq!(goal_titled(&plan, "Upload in parts")["total"], 1);
    assert_eq!(plan["groups"].as_array().unwrap().len(), 1, "{plan}");
}

#[tokio::test]
async fn a_removed_agent_leaves_its_finished_steps_in_an_owners_goal() {
    let mut rig = rig().await;
    let (first, other) = (agent(&mut rig).await, agent(&mut rig).await);
    report(&mut rig, &first, stated(&[("a", "done"), ("b", "todo")])).await;
    report(&mut rig, &other, stated(&[("c", "done")])).await;
    let (_, uploads) = owners_goal(&mut rig).await;
    let assign = json!({"op": "assign", "session_id": first, "goal": uploads});
    edit(&mut rig, assign).await;
    let store = rig.store();
    for id in [&first, &other] {
        let mut stored = store.get_session(id).unwrap().unwrap();
        stored.state = SessionState::Done;
        store.upsert_session(&stored).unwrap();
    }
    let before = changed(&get(&mut rig).await).len();
    let removed = rig
        .ok("sessions.remove", json!({"ids": [first, other]}))
        .await;
    assert_eq!(removed["removed"], json!([first, other]), "{removed}");
    let plan = get(&mut rig).await;
    let goal = goal_titled(&plan, "Uploads");
    assert_eq!(
        (&goal["done"], &goal["total"]),
        (&json!(1), &json!(1)),
        "{plan}"
    );
    assert_eq!(goal["session_ids"], json!([]));
    assert_eq!(goal["steps"][0]["id"], format!("{first}:a"));
    // The one that was not assigned left nothing, and nothing of this is news.
    assert_eq!(plan["groups"].as_array().unwrap().len(), 1, "{plan}");
    assert_eq!(changed(&plan).len(), before, "{plan}");
}

#[tokio::test]
async fn asking_for_a_plan_is_typed_into_the_terminal() {
    let mut rig = rig().await;
    let id = id_of(&rig.scratch(json!({"first_prompt": "x"})).await);
    let (code, _) = rig.err("plan.ask", json!({"session_id": id})).await;
    assert_eq!(code, -32005);
    let _yard = rig.yard(&id).await;
    rig.wait_terminal(&id, "elsewhere").await;
    let asked = rig.ok("plan.ask", json!({"session_id": id})).await;
    let paste = asked["type"][0]["paste"].as_str().unwrap();
    assert!(paste.contains("/usr/bin/true plan set"), "{asked}");
    assert_eq!(asked["type"][1], json!({"key": "enter"}));
}

#[tokio::test]
async fn a_stale_step_is_counted_once_as_stale() {
    let mut rig = rig().await;
    let id = agent(&mut rig).await;
    rig.event(&id, "UserPromptSubmit", json!({"prompt": "go"}))
        .await;
    let steps = [("a", "running"), ("b", "waiting"), ("c", "done")];
    report(&mut rig, &id, stated(&steps)).await;
    rig.event(&id, "Stop", json!({})).await;
    // Who waits does not work: only what runs is stale, as long as the agent has not ended.
    let counts = get(&mut rig).await["counts"].clone();
    let want = json!({"done": 1, "running": 0, "waiting": 1, "failed": 0,
        "todo": 0, "skipped": 0, "stale": 1});
    assert_eq!(counts, want);

    rig.ok("sessions.finish", json!({"id": id})).await;
    let counts = get(&mut rig).await["counts"].clone();
    assert_eq!(
        (&counts["waiting"], &counts["stale"]),
        (&json!(0), &json!(2))
    );
}

#[tokio::test]
async fn a_step_is_listed_once_from_how_it_was_seen() {
    let mut rig = rig().await;
    let id = agent(&mut rig).await;
    let steps = [("a", "todo"), ("b", "todo")];
    report(&mut rig, &id, stated(&steps)).await;
    set(&mut rig, &id, "a", "running").await;
    later(&rig, 10);
    set(&mut rig, &id, "b", "running").await;
    later(&rig, 10);
    set(&mut rig, &id, "a", "done").await;
    // It went and came back.
    set(&mut rig, &id, "b", "todo").await;
    let plan = get(&mut rig).await;
    assert_eq!(changed(&plan), [change("a", "todo", "done")]);

    later(&rig, 10);
    rig.ok("plan.seen", json!({})).await;
    later(&rig, 10);
    set(&mut rig, &id, "a", "failed").await;
    let plan = get(&mut rig).await;
    assert_eq!(changed(&plan), [change("a", "done", "failed")]);

    // A step that is new since then stays new, whatever it did since.
    let more = stated(&[("a", "failed"), ("b", "todo"), ("c", "done")]);
    later(&rig, 10);
    report(&mut rig, &id, more).await;
    later(&rig, 10);
    set(&mut rig, &id, "c", "failed").await;
    let newest = changed(&get(&mut rig).await)[0].clone();
    assert_eq!(newest, change("c", "", "failed"));
    assert_eq!(changed(&get(&mut rig).await).len(), 2);
}

#[tokio::test]
async fn a_plan_without_steps_takes_the_plan_back() {
    let mut rig = rig().await;
    let id = agent(&mut rig).await;
    report(&mut rig, &id, stated(&[("a", "todo")])).await;
    for empty in [
        json!({"groups": []}),
        json!({"groups": [{"id": "g", "title": "G", "goals": []}]}),
    ] {
        report(&mut rig, &id, stated(&[("a", "todo")])).await;
        let params = json!({"session_id": id, "plan": empty});
        assert_eq!(rig.ok("plan.report", params).await["steps"], 0);
        let plan = get(&mut rig).await;
        assert_eq!(goal_of(&plan, &id)["source"], "project", "{plan}");
        let shown = rig.ok("plan.show", json!({"session_id": id})).await;
        assert!(shown["plan"].is_null(), "{shown}");
    }
}

#[tokio::test]
async fn the_owners_goal_stays_when_its_group_is_gone() {
    let mut rig = rig().await;
    let id = agent(&mut rig).await;
    let plan = json!({"groups": [{"id": "v1", "title": "Version 1", "goals": [
        {"id": "x", "title": "X", "steps": [{"id": "a", "title": "a", "state": "todo"}]}]}]});
    report(&mut rig, &id, plan).await;
    let group = get(&mut rig).await["groups"][0]["id"].clone();
    edit(
        &mut rig,
        json!({"op": "add_goal", "group": group, "title": "Mine"}),
    )
    .await;
    // The agent goes on to its next version.
    report(&mut rig, &id, stated(&[("b", "todo")])).await;
    let plan = get(&mut rig).await;
    let mine = goal_titled(&plan, "Mine")["id"].clone();
    let of = plan["groups"].as_array().unwrap().iter();
    let mut of = of.filter(|g| g["id"] == group);
    assert_eq!(of.next().unwrap()["title"], "Version 1", "{plan}");

    edit(&mut rig, json!({"op": "delete", "id": mine})).await;
    let plan = get(&mut rig).await;
    assert!(!plan.to_string().contains("Version 1"), "{plan}");
}

#[tokio::test]
async fn two_thousand_steps_with_full_titles_fit_and_a_longer_plan_is_refused_at_its_place() {
    let mut rig = rig().await;
    let id = agent(&mut rig).await;
    let plan = |note: usize| {
        let step = |n: usize| {
            json!({"id": format!("step-{n}"), "title": "t".repeat(200), "state": "todo",
                "note": "n".repeat(note)})
        };
        let steps: Vec<Value> = (0..2000).map(step).collect();
        json!({"goals": [{"id": "g", "title": "G", "steps": steps}]})
    };
    let params = json!({"session_id": id, "plan": plan(0)});
    assert_eq!(rig.ok("plan.report", params).await["steps"], 2000);

    let params = json!({"session_id": id, "plan": plan(500)});
    let refused = rig.client.call(1, "plan.report", params).await["error"].clone();
    let path = refused["data"]["path"].as_str().unwrap();
    assert!(path.starts_with("goals[0].steps["), "{refused}");
}

/// Looks at the file until it holds `text`.
async fn holds(file: &std::path::Path, text: &str) -> bool {
    for _ in 0..100 {
        if std::fs::read_to_string(file).is_ok_and(|t| t.contains(text)) {
            return true;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    false
}

#[tokio::test]
async fn a_write_that_failed_is_tried_again_also_at_the_stop() {
    let mut rig = rig().await;
    let id = agent(&mut rig).await;
    let file = rig.cfg.data_dir.join("plan.json");
    // Nothing can be written where this folder stands.
    let in_the_way = rig.cfg.data_dir.join("plan.json.new");
    for step in ["while-running", "at-the-stop"] {
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        std::fs::create_dir_all(in_the_way.join("full")).unwrap();
        report(&mut rig, &id, stated(&[(step, "todo")])).await;
        // The writer has had its try.
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        assert!(!std::fs::read_to_string(&file).is_ok_and(|t| t.contains(step)));
        std::fs::remove_dir_all(&in_the_way).unwrap();
        if step == "at-the-stop" {
            rig.stop_core().await;
        }
        assert!(holds(&file, step).await, "{step}");
    }
}

#[tokio::test]
async fn a_broken_plan_file_is_said_once_and_the_first_copy_stays() {
    let mut rig = rig().await;
    let file = rig.cfg.data_dir.join("plan.json");
    for text in ["{ first", "{ second"] {
        rig.stop_core().await;
        std::fs::write(&file, text).unwrap();
        rig.start_core().await;
        let notes = get(&mut rig).await["notes"].to_string();
        assert!(notes.contains("could not be read"), "{notes}");
        let seen = rig.ok("plan.seen", json!({})).await;
        assert!(seen.get("notes").is_none(), "{seen}");
    }
    let first = std::fs::read_to_string(rig.cfg.data_dir.join("plan.json.broken")).unwrap();
    assert_eq!(first, "{ first");
    let second = std::fs::read_to_string(rig.cfg.data_dir.join("plan.json.broken.2")).unwrap();
    assert_eq!(second, "{ second");
}

#[tokio::test]
async fn a_change_of_a_step_that_is_gone_is_not_listed() {
    let mut rig = rig().await;
    let id = agent(&mut rig).await;
    report(&mut rig, &id, stated(&[("a", "todo"), ("b", "todo")])).await;
    set(&mut rig, &id, "a", "failed").await;
    set(&mut rig, &id, "b", "failed").await;
    report(&mut rig, &id, stated(&[("b", "failed")])).await;
    let plan = get(&mut rig).await;
    assert_eq!(changed(&plan), [change("b", "todo", "failed")]);
}

#[tokio::test]
async fn a_step_stated_again_under_another_id_is_not_news() {
    let mut rig = rig().await;
    let id = agent(&mut rig).await;
    report(&mut rig, &id, stated(&[("a", "todo")])).await;
    set(&mut rig, &id, "a", "done").await;
    let since = step(&get(&mut rig).await, "a")["since"].clone();
    rig.ok("plan.seen", json!({})).await;
    later(&rig, 600);
    let mut again = stated(&[("a2", "done")]);
    again["groups"][0]["goals"][0]["steps"][0]["title"] = json!("Step a");
    report(&mut rig, &id, again).await;
    let plan = get(&mut rig).await;
    assert_eq!(step(&plan, "a2")["since"], since, "{plan}");
    assert!(changed(&plan).is_empty(), "{plan}");
}

#[tokio::test]
async fn ended_subagents_that_no_step_speaks_of_fold_and_name_the_failed_one() {
    let mut rig = rig().await;
    let id = id_of(&rig.scratch(json!({"first_prompt": "x"})).await);
    let _yard = rig.yard(&id).await;
    rig.wait_terminal(&id, "elsewhere").await;
    report(&mut rig, &id, stated(&[("a", "todo")])).await;
    subagents(&rig.cfg.home, &id);
    for _ in 0..300 {
        let plan = get(&mut rig).await;
        if plan.to_string().contains("subagents finished") {
            let seen = goal_titled(&plan, "Seen by Switchyard");
            let line = &seen["steps"][1];
            assert_eq!(line["id"], "w:ended", "{plan}");
            assert_eq!(line["title"], "2 subagents finished, 1 failed");
            assert_eq!(line["note"], "Failed: try the old way");
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    panic!("never folded");
}

#[tokio::test]
async fn a_step_that_waits_for_the_owner_says_you_however_it_is_put() {
    let theirs = [
        "you",
        " You ",
        "owner",
        "user",
        "the user",
        "The   User",
        "me",
        "human",
        "the owner",
        "your answer",
        "Your approval",
        "your review",
        "your decision",
        "the owner's go-ahead",
        "the user\u{2019}s word",
        "user approval",
        "owner review",
    ];
    let others = [
        "review",
        "the other pull request",
        "CI",
        "users of the API",
        "your other agent",
    ];
    let mut rig = rig().await;
    let id = agent(&mut rig).await;
    let all: Vec<&str> = theirs.iter().chain(&others).copied().collect();
    let steps: Vec<Value> = all
        .iter()
        .enumerate()
        .map(|(n, whom)| {
            json!({"id": format!("w{n}"), "title": format!("Step {n}"), "state": "waiting",
                "waiting_for": whom})
        })
        .collect();
    let plan = json!({"groups": [{"id": "g", "title": "G", "goals": [
        {"id": "o", "title": "O", "steps": steps}]}]});
    report(&mut rig, &id, plan).await;
    let plan = get(&mut rig).await;
    let waits: Vec<&str> = plan["waits"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|w| w["kind"] == "step")
        .map(|w| w["step"].as_str().unwrap())
        .collect();
    for (n, whom) in all.iter().enumerate() {
        let id = format!("w{n}");
        let is_theirs = n < theirs.len();
        assert_eq!(waits.contains(&id.as_str()), is_theirs, "{whom:?}");
        let shown = step(&plan, &id)["waiting_for"].as_str().unwrap();
        assert_eq!(shown == "you", is_theirs, "{whom:?} shown as {shown:?}");
    }
}

#[tokio::test]
async fn the_log_says_when_a_step_that_was_stated_as_running_began() {
    let mut rig = rig().await;
    let s = rig.scratch(json!({"first_prompt": "x"})).await;
    let id = id_of(&s);
    get(&mut rig).await;
    report(&mut rig, &id, stated(&[("a", "running"), ("b", "todo")])).await;
    let plan = get(&mut rig).await;
    // It is no news to the owner.
    assert!(changed(&plan).is_empty(), "{plan}");
    let file = rig.cfg.data_dir.join("plan-log.jsonl");
    let entries = || -> Vec<(String, Value, String)> {
        let text = std::fs::read_to_string(&file).unwrap_or_default();
        text.lines()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            // Beside what Core sees by itself.
            .filter(|c| c["step"] != "work")
            .map(|c| {
                let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
                (text(&c["step"]), c["from"].clone(), text(&c["to"]))
            })
            .collect()
    };
    for _ in 0..300 {
        if !entries().is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(
        entries(),
        [("a".to_string(), Value::Null, "running".to_string())]
    );
    later(&rig, 10);
    set(&mut rig, &id, "a", "done").await;
    let plan = get(&mut rig).await;
    assert_eq!(changed(&plan), [change("a", "running", "done")]);
}
