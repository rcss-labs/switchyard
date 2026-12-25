//! The plan of the fake Core: the two fixtures of the contract, and edits enough for the tests
//! and pictures.

use super::FakeData;
use chrono::{Duration, Utc};
use serde_json::{json, Value};
use switchyard_proto::{
    progress::Progress, AgentKind, Plan, PlanEdit, PlanGoal, PlanGroup, PlanSource, SessionState,
    Step, WaitingReason,
};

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

/// A plan as it looks on a working day: eight agents, one with 11 steps in 3 goals, one asking, one
/// failed, two finished, a goal that two agents share and one that nobody works on. The same as the
/// KDE app's `planfixture.h`.
pub fn busy_plan(data: &mut FakeData) {
    let now = Utc::now();
    let ago = |minutes: i64| now - Duration::minutes(minutes);
    let example = data.sessions.first().cloned().expect("a sample agent");
    use SessionState::{Done, Failed, Running, WaitingOnMe};
    let agents = [
        (
            "yum",
            "Yumdrake in Switchyard",
            Running,
            AgentKind::Claude,
            "switchyard",
        ),
        (
            "helper",
            "Codex helper that writes the release notes of the next version",
            WaitingOnMe,
            AgentKind::Codex,
            "switchyard",
        ),
        (
            "timeline",
            "Timeline fix: events of one day are drawn over each other",
            Running,
            AgentKind::Claude,
            "switchyard",
        ),
        (
            "docdb",
            "Move dev Mongo to DocumentDB",
            Done,
            AgentKind::Claude,
            "infra",
        ),
        (
            "ami",
            "Rotate the Packer base AMI in all three regions",
            Done,
            AgentKind::Codex,
            "infra",
        ),
        (
            "jenkins",
            "Jenkins agent image fails one build in five",
            Failed,
            AgentKind::Claude,
            "infra",
        ),
        (
            "eks",
            "EKS node group autoscaling",
            Running,
            AgentKind::Claude,
            "infra",
        ),
        (
            "state",
            "Terraform state move",
            Running,
            AgentKind::Claude,
            "infra",
        ),
    ];
    data.sessions = agents
        .into_iter()
        .map(|(id, name, state, agent, repo)| {
            let mut s = example.clone();
            (s.id, s.name, s.state, s.agent) = (id.into(), name.into(), state, agent);
            s.host = "local".into();
            s.repo_path = Some(format!("/home/sam/code/{repo}"));
            s.branch = Some(format!("feat/{id}"));
            (s.source_item_id, s.question, s.waiting_reason) = (None, None, None);
            (s.progress, s.failure_reason, s.pr_url) = (None, None, None);
            match id {
                "yum" => {
                    s.progress = Some(Progress {
                        working_since: Some(ago(121)),
                        ..Progress::default()
                    })
                }
                "helper" => {
                    s.waiting_reason = Some(WaitingReason::Question);
                    s.question = serde_json::from_value(json!({"id": "q1", "kind": "choice",
                        "title": "Should the notes name the redesign?",
                        "text": "Should the notes name the redesign?", "yes_no": false, "position": 1,
                        "count": 1, "asked_at": ago(4)}))
                    .ok();
                }
                "jenkins" => {
                    s.failure_reason = Some("The agent's terminal ended with status 1.".into())
                }
                _ => {}
            }
            s
        })
        .collect();

    let step = |id: &str, title: &str, state: &str, session: &str, minutes: i64| {
        let mut step = json!({"id": id, "title": title, "state": state, "source": "stated"});
        if !session.is_empty() {
            step["session_id"] = json!(session);
        }
        if minutes > 0 {
            step["since"] = json!(ago(minutes));
        }
        step
    };
    let with = |mut step: Value, key: &str, value: &str| {
        step[key] = json!(value);
        step
    };
    let goal = |id: &str, title: &str, sessions: &[&str], steps: Vec<Value>| {
        let done = steps.iter().filter(|s| s["state"] == "done").count();
        json!({"id": id, "title": title, "source": "stated", "session_ids": sessions,
            "done": done, "total": steps.len(), "steps": steps})
    };
    let review = "Final review of everything, on all three desktops and against a real Yumdrake";
    let release = vec![
        goal(
            "api",
            "Deploy runs in Core",
            &["yum"],
            vec![
                step("types", "Shared types of the runs", "done", "yum", 180),
                step("client", "Client for the Yumdrake API", "done", "yum", 150),
                step("login", "Sign-in of the agents", "done", "yum", 130),
                step("relay", "Relay to hosts", "done", "yum", 95),
            ],
        ),
        goal(
            "apps",
            "The screens of the three apps",
            &["yum"],
            vec![
                step("kde", "KDE settings and the runs screen", "done", "yum", 70),
                step(
                    "gnome",
                    "GNOME settings and the runs screen",
                    "done",
                    "yum",
                    55,
                ),
                step("mac", "macOS settings", "done", "yum", 40),
                with(
                    step("review", review, "running", "yum", 12),
                    "by",
                    "Core reviewer",
                ),
            ],
        ),
        goal(
            "ship",
            "Release 0.1.20",
            &["yum"],
            vec![
                step("notes", "What is new in 0.1.20", "todo", "yum", 0),
                step("merge", "Merge", "todo", "yum", 0),
                step("tag", "Release 0.1.20", "todo", "yum", 0),
            ],
        ),
        goal(
            "notes",
            "Release notes",
            &["helper"],
            vec![
                step(
                    "draft",
                    "Draft from the merged pull requests",
                    "done",
                    "helper",
                    30,
                ),
                with(
                    with(
                        step(
                            "ask",
                            "Choose what to say about the redesign",
                            "waiting",
                            "helper",
                            4,
                        ),
                        "waiting_for",
                        "you",
                    ),
                    "note",
                    "Two wordings are ready.",
                ),
                step("final", "Publish with the release", "todo", "helper", 0),
            ],
        ),
        goal(
            "timeline",
            "Timeline that can be read",
            &["timeline"],
            vec![
                step(
                    "repro",
                    "Show the overlap in a test",
                    "done",
                    "timeline",
                    60,
                ),
                step("rows", "One row for each event", "done", "timeline", 35),
                step(
                    "dark",
                    "Colours in the dark theme",
                    "running",
                    "timeline",
                    9,
                ),
                step("narrow", "Narrow window", "todo", "timeline", 0),
                step("pics", "Pictures for you", "todo", "timeline", 0),
            ],
        ),
    ];
    let infra = vec![
        goal(
            "docdb",
            "DocumentDB in dev",
            &["docdb"],
            vec![
                step("module", "Terraform module", "done", "docdb", 500),
                step("move", "Move the data", "done", "docdb", 400),
            ],
        ),
        goal(
            "ami",
            "New base AMI",
            &["ami"],
            vec![
                step("bake", "Bake", "done", "ami", 900),
                step("roll", "Roll out", "done", "ami", 800),
            ],
        ),
        goal(
            "image",
            "Stable Jenkins agent image",
            &["jenkins"],
            vec![
                step("find", "Find why it fails", "done", "jenkins", 90),
                with(
                    step("fix", "Pin the plugin versions", "failed", "jenkins", 20),
                    "note",
                    "The build of the image fails: plugin checksum does not match.",
                ),
                step("roll", "Roll out the image", "todo", "jenkins", 0),
            ],
        ),
        goal(
            "cluster",
            "Dev cluster scales by itself",
            &["eks", "state"],
            vec![
                step("asg", "Autoscaling policy", "running", "eks", 25),
                step(
                    "move",
                    "Move the state of the node group",
                    "running",
                    "state",
                    14,
                ),
                step("plan", "Plan in TerraDuckTel", "todo", "eks", 0),
                step("both", "Check both clusters", "todo", "", 0),
            ],
        ),
    ];
    let later = vec![goal(
        "later",
        "Clean up old scratch agents",
        &[],
        vec![step("list", "List them", "todo", "", 0)],
    )];
    let group = |id: &str, title: &str, goals: Vec<Value>| json!({"id": id, "title": title, "source": "stated", "goals": goals});
    let change = |minutes: i64, group: &str, goal: &str, step: &str, title: &str, to: &str| {
        json!({"at": ago(minutes), "group": group, "goal": goal, "step": step, "title": title,
            "from": "running", "to": to})
    };
    let plan = json!({
        "groups": [group("release", "Version 0.1.20", release),
            group("infra", "Infrastructure", infra), group("later", "Later", later)],
        "counts": {"done": 15, "running": 4, "waiting": 1, "failed": 1, "todo": 10, "skipped": 0},
        "seen_at": ago(120),
        "changes": [change(40, "release", "apps", "mac", "macOS settings", "done"),
            change(20, "infra", "image", "fix", "Pin the plugin versions", "failed")],
        "waits": [
            {"kind": "question", "session_id": "helper", "question_id": "q1",
             "title": "Answer the question in the terminal",
             "text": "Should the notes name the redesign, or only list what changed?", "since": ago(4)},
            {"kind": "step", "session_id": "helper", "goal": "notes", "step": "ask",
             "title": "Choose what to say about the redesign", "text": "Two wordings are ready.",
             "since": ago(4)},
        ],
        "notes": [], "taught_text": "",
    });
    data.plan = Some(serde_json::from_value(plan).expect("the busy plan"));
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
