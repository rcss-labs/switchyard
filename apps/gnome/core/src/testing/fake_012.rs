//! What the fake Core does for progress, the ticket check, what agents should know and
//! attachments (docs/api.md, 0.1.12).

use super::fake_core::FakeData;
use chrono::Utc;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::time::Duration;
use switchyard_proto::*;

#[derive(Default)]
pub struct FakeLater {
    /// Says the four capabilities. Off: a Core of an earlier version, which knows none of it.
    pub on: bool,
    /// What `sessions.progress` answers, by agent.
    pub progress: BTreeMap<String, SessionProgress>,
    /// What `inbox.ready` answers, by item.
    pub checks: BTreeMap<String, TicketCheck>,
    /// What `teach.*` answers, by project.
    pub teach: BTreeMap<String, TeachView>,
    pub teach_failure: Option<(i64, String)>,
    /// `sessions.attach` fails with this.
    pub attach_failure: Option<(i64, String)>,
    /// The next answer of one of these methods is read now and sent this much later.
    pub late: HashMap<String, Duration>,
}

impl FakeLater {
    pub(super) fn capabilities(&self) -> &'static [&'static str] {
        if !self.on {
            return &[];
        }
        &[
            CAPABILITY_PROGRESS,
            CAPABILITY_TICKET_CHECK,
            CAPABILITY_TEACH,
            CAPABILITY_ATTACHMENTS,
        ]
    }
}

fn param<'a>(params: &'a Value, name: &str) -> &'a str {
    params[name].as_str().unwrap_or_default()
}

/// Invented progress, a ticket check and what was said twice, for the pictures.
pub fn sample_later(data: &mut FakeData) {
    data.later.on = true;
    let step = |text: &str, state| ProgressStep {
        text: text.into(),
        state,
    };
    let done = [
        "Read the Terraform module",
        "Find who connects to Mongo",
        "Write the DocumentDB module",
        "Add the parameter group",
        "Run terraform validate",
        "Write the copy script",
        "Try the copy on a sample",
        "Check the indexes",
        "Update the connection strings",
    ];
    let mut steps: Vec<ProgressStep> = done.map(|t| step(t, StepState::Done)).to_vec();
    steps.push(step("Writing the cut-over plan", StepState::InProgress));
    for text in [
        "Open the pull request",
        "Ask for a review",
        "Note what is left",
    ] {
        steps.push(step(text, StepState::Pending));
    }
    let review = vec![
        step("Read the diff", StepState::Done),
        step("Check the security group rules", StepState::InProgress),
    ];
    let list = |worker: &str, role: Option<&str>, steps: Vec<ProgressStep>| ProgressList {
        worker: worker.into(),
        role: role.map(Into::into),
        steps,
        updated_at: Utc::now(),
    };
    data.later.progress.insert(
        "ag-docdb".into(),
        SessionProgress {
            lists: vec![
                list("main", None, steps),
                list("a1", Some("code-reviewer"), review),
            ],
            activity: None,
        },
    );
    let progress = |minutes, done, total, current: &str, has_list: bool| Progress {
        working_since: Some(Utc::now() - chrono::Duration::minutes(minutes)),
        done,
        total,
        current: has_list.then(|| current.into()),
        activity: (!has_list).then(|| current.into()),
        activity_at: Some(Utc::now()),
        has_list,
    };
    for session in &mut data.sessions {
        session.progress = match session.id.as_str() {
            "ag-docdb" => {
                session.state = SessionState::Running;
                session.waiting_reason = None;
                session.question = None;
                Some(progress(18, 9, 13, "Writing the cut-over plan", true))
            }
            "ag-certs" => Some(progress(65, 4, 7, "Rotating the second agent", true)),
            "ag-scratch" => Some(progress(2, 0, 0, "Runs: cargo test upload", false)),
            _ => None,
        };
    }
    for item in ["item-do-4702", "item-do-4710"] {
        data.later.checks.insert(
            item.into(),
            TicketCheck {
                item_id: item.into(),
                state: ReadyState::Ready,
                found: vec![
                    "What should change".into(),
                    "How to tell that it is done".into(),
                ],
                missing: vec!["Which environment".into(), "Who approves the change".into()],
                question: Some(
                    "Two things before this can be started: which environment is it for, and \
                     who approves the change?"
                        .into(),
                ),
                ask: Some(ReadyAsk {
                    whom: Some("Dana".into()),
                    action: Some("comment".into()),
                    blocked: None,
                }),
                asked_at: None,
                checked_at: Some(Utc::now()),
                problem: None,
            },
        );
    }
    let entry = |id: &str, said: &str, conversations, line: &str, state| TeachEntry {
        id: id.into(),
        said: said.into(),
        conversations,
        line: line.into(),
        state,
        files: vec!["CLAUDE.md".into(), "AGENTS.md".into()],
        branch: Some("switchyard/agents-know".into()),
        pull_url: (state != TeachEntryState::Open)
            .then(|| "https://github.com/acme/infra/pull/77".into()),
    };
    let project = "/home/dev/IdeaProjects/infra";
    data.later.teach.insert(
        project.into(),
        TeachView {
            project: project.into(),
            state: TeachState::Idle,
            looked_at: Some(Utc::now()),
            days: 30,
            problem: None,
            notes: vec![],
            entries: vec![
                entry(
                    "e1",
                    "don't run terraform apply here, the pipeline does that",
                    4,
                    "Never run terraform apply locally: the pipeline applies after the merge.",
                    TeachEntryState::Open,
                ),
                entry(
                    "e2",
                    "use the dev profile for aws",
                    3,
                    "Pass --profile dev to every AWS command in this repository.",
                    TeachEntryState::PullRequest,
                ),
            ],
        },
    );
}

pub(super) fn dispatch(
    data: &mut FakeData,
    name: &str,
    params: &Value,
    events: &mut Vec<Event>,
) -> Result<Value, (i64, String)> {
    let missing = || (error_code::NOT_FOUND, "not found".to_string());
    if !data.later.on {
        return Err((error_code::METHOD_NOT_FOUND, "method not found".into()));
    }
    match name {
        method::SESSIONS_PROGRESS => Ok(json!(data
            .later
            .progress
            .get(param(params, "id"))
            .cloned()
            .unwrap_or_default())),
        method::INBOX_READY => {
            let check = data.later.checks.get(param(params, "id"));
            check.map(|c| json!(c)).ok_or_else(missing)
        }
        method::SESSIONS_ATTACH => {
            if let Some(failure) = data.later.attach_failure.clone() {
                return Err(failure);
            }
            let paths: Vec<String> =
                serde_json::from_value(params["paths"].clone()).unwrap_or_default();
            let files: Vec<AttachedFile> = paths
                .iter()
                .map(|path| {
                    let name = path.rsplit('/').next().unwrap_or(path).to_string();
                    AttachedFile {
                        path: format!("/work/.switchyard/attachments/{name}"),
                        name,
                        bytes: 1,
                        kind: AttachmentKind::Other,
                    }
                })
                .collect();
            let typed: Vec<String> = files.iter().map(|f| format!("'{}'", f.path)).collect();
            Ok(json!(Attached {
                files,
                steps: vec![Step::Paste(typed.join(" "))],
            }))
        }
        _ => {
            if let Some(failure) = data.later.teach_failure.clone() {
                return Err(failure);
            }
            let project = param(params, "project").to_string();
            let view = data.later.teach.get_mut(&project).ok_or_else(missing)?;
            match name {
                method::TEACH_LOOK => {
                    view.state = TeachState::Looking;
                    view.looked_at = Some(Utc::now());
                }
                method::TEACH_ADD | method::TEACH_REFUSE => {
                    let id = param(params, "id");
                    let entry = view.entries.iter_mut().find(|e| e.id == id);
                    let entry = entry.ok_or_else(missing)?;
                    if name == method::TEACH_ADD {
                        entry.state = TeachEntryState::Branch;
                        entry.branch = Some("switchyard/agents-know".into());
                        if let Some(line) = params["line"].as_str() {
                            entry.line = line.to_string();
                        }
                    } else if params["undo"].as_bool() == Some(true) {
                        entry.state = TeachEntryState::Open;
                    } else {
                        entry.state = TeachEntryState::Refused;
                    }
                }
                _ => {}
            }
            let view = view.clone();
            if name != method::TEACH_LIST {
                let open = view
                    .entries
                    .iter()
                    .filter(|e| e.state == TeachEntryState::Open)
                    .count() as u32;
                events.push(Event::TeachChanged { project, open });
            }
            Ok(json!(view))
        }
    }
}
