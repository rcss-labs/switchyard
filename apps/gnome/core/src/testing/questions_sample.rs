//! One agent for each thing the orange dropdown can show, for the demo and the pictures
//! (`switchyard-fake-core --questions`), the same cases as the Mac app's.

use super::{sample_data, FakeData};
use chrono::{Duration, Utc};
use switchyard_proto::*;

fn base(id: &str, kind: QuestionKind, title: &str, text: &str) -> Question {
    Question {
        id: id.into(),
        kind,
        title: title.into(),
        text: text.into(),
        detail: None,
        yes_no: false,
        questions: vec![],
        from: None,
        dialog: None,
        dialog_command: None,
        incomplete: false,
        brief: false,
        position: 1,
        count: 1,
        asked_at: Utc::now(),
    }
}

fn permission(id: &str, title: &str, text: &str, detail: &str) -> Question {
    Question {
        detail: Some(detail.into()),
        yes_no: true,
        ..base(id, QuestionKind::Permission, title, text)
    }
}

fn asked(question: &str, header: &str, multi: bool, options: &[(&str, &str)]) -> AskedQuestion {
    AskedQuestion {
        question: question.into(),
        header: header.into(),
        multi,
        options: options
            .iter()
            .map(|(label, description)| QuestionOption {
                label: label.to_string(),
                description: description.to_string(),
            })
            .collect(),
    }
}

fn choice(id: &str, questions: Vec<AskedQuestion>) -> Question {
    let first = questions[0].question.clone();
    Question {
        questions,
        ..base(id, QuestionKind::Choice, &first, &first)
    }
}

/// Replaces the sample agents with those that ask.
pub fn enable_questions(data: &mut FakeData) {
    let template = sample_data().sessions[0].clone();
    let mut sessions = vec![];
    let mut add = |id: &str, name: &str, question: Option<Question>, last: Option<&str>| {
        let dialog = question
            .as_ref()
            .is_some_and(|q| q.kind != QuestionKind::Message);
        sessions.push(Session {
            id: id.into(),
            name: name.into(),
            source_item_id: None,
            agent: AgentKind::Claude,
            workspace_kind: WorkspaceKind::Scratch,
            path: format!("/home/dev/switchyard/scratch/{id}"),
            repo_path: None,
            branch: None,
            base_branch: None,
            state: SessionState::WaitingOnMe,
            waiting_reason: Some(if dialog {
                WaitingReason::Terminal
            } else {
                WaitingReason::Question
            }),
            question,
            terminal: TerminalStatus::Wanted,
            last_message: last.map(str::to_string),
            created_at: Utc::now() - Duration::minutes(60 - sessions.len() as i64),
            ..template.clone()
        });
    };

    add(
        "q-command",
        "Create the dev DocumentDB cluster",
        Some(permission(
            "qc",
            "Wants to run a command",
            "Create the DocumentDB cluster in the dev account",
            "aws docdb create-db-cluster --db-cluster-identifier dev-docdb --engine docdb --profile dev --region eu-west-1",
        )),
        None,
    );
    add(
        "q-tests",
        "Run the tests",
        Some(Question {
            brief: true,
            ..permission(
                "qt",
                "Wants to run a command",
                "Run the tests",
                "cargo test",
            )
        }),
        None,
    );
    add(
        "q-edit",
        "Raise the node group size",
        Some(permission(
            "qe",
            "Wants to edit a file",
            "Wants to edit a file",
            "/home/dev/IdeaProjects/infra/envs/dev/eks.tf",
        )),
        None,
    );
    let database = asked(
        "Which database should the dev environment use?",
        "Database",
        false,
        &[
            ("DocumentDB", "Managed, the same API as today"),
            ("MongoDB Atlas", "Managed by MongoDB, needs a new account"),
            ("Keep the EC2 instance", "Nothing moves"),
        ],
    );
    add(
        "q-choice",
        "Move dev Mongo",
        Some(choice("q1c", vec![database])),
        None,
    );
    let region = asked(
        "Which region should the cluster be in?",
        "Region",
        false,
        &[
            ("eu-west-1", "Where the rest of dev runs"),
            ("eu-central-1", "Nearer to the team"),
        ],
    );
    let extras = asked(
        "What should be added with it?",
        "Extras",
        true,
        &[
            ("CloudWatch alarms", "CPU, memory and connections"),
            ("Daily backups", "Kept for 7 days"),
            ("Audit logs", ""),
        ],
    );
    add(
        "q-choices",
        "Set up the cluster",
        Some(choice("q2c", vec![region, extras])),
        None,
    );
    add(
        "q-plan",
        "Rotate the Jenkins certificates",
        Some(base(
            "qp",
            QuestionKind::Plan,
            "Has a plan for you",
            "1. Build the agent images with the new CA bundle, tagged 2026-12.\n2. Point one pod template at the new image and run the smoke job.\n3. Switch the other templates, one at a time.\n4. Remove the old certificate from the bundle after a week.\n\nNothing is changed in prod before step 3, and each step can be undone by pointing the template back.",
        )),
        None,
    );
    add(
        "q-message",
        "Add the NAT gateway alarm",
        Some(Question {
            yes_no: true,
            ..base(
                "qm",
                QuestionKind::Message,
                "Should I apply it to the dev account now?",
                "I added the alarm to modules/network/alarms.tf. It fires when ErrorPortAllocation is above 0 for five minutes, and sends to the on-call SNS topic.\n\nterraform validate passes. Should I apply it to the dev account now?",
            )
        }),
        None,
    );
    add(
        "q-finished",
        "Tag the EBS volumes",
        None,
        Some("All 41 volumes in the dev account have the Owner and Env tags now.\n\nTwo snapshots had no volume any more; I listed them in notes/orphans.md and left them alone."),
    );
    let script = (1..=14)
        .map(|i| format!("aws s3 sync ./build/site-{i} s3://acme-static-{i}.example.com --delete --cache-control max-age=300 --profile dev --region eu-west-1"))
        .collect::<Vec<_>>()
        .join(" && \\\n");
    add(
        "q-long",
        "Publish every static site",
        Some(permission(
            "ql",
            "Wants to run a command",
            "Publish all fourteen sites",
            &script,
        )),
        None,
    );
    add(
        "q-many",
        "Check the module docs",
        Some(Question {
            from: Some("Explore".into()),
            count: 3,
            ..permission(
                "q13",
                "Wants to use WebFetch",
                "Read the provider's changelog",
                r#"{"url": "https://registry.terraform.io/providers/hashicorp/aws/latest/docs"}"#,
            )
        }),
        None,
    );
    add(
        "q-failed",
        "Restart the staging runner",
        Some(permission(
            "qf",
            "Wants to run a command",
            "Restart the runner",
            "kubectl -n ci rollout restart deploy/runner",
        )),
        None,
    );
    add(
        "q-elsewhere",
        "Open in another window",
        Some(permission(
            "qw",
            "Wants to run a command",
            "List the clusters",
            "aws eks list-clusters --profile dev --region eu-west-1",
        )),
        None,
    );
    let elsewhere = sessions.last_mut().expect("just added");
    elsewhere.agent = AgentKind::Codex;
    elsewhere.terminal = TerminalStatus::Elsewhere;

    data.wanted_on_register = sessions
        .iter()
        .filter(|s| s.terminal == TerminalStatus::Wanted)
        .map(|s| s.id.clone())
        .collect();
    let changelog = sessions
        .iter()
        .find(|s| s.id == "q-many")
        .and_then(|s| s.question.clone())
        .expect("its question");
    data.queued_questions.insert(
        "q-many".into(),
        (2..=3)
            .map(|position| Question {
                id: format!("q1{position}x"),
                position,
                ..changelog.clone()
            })
            .collect(),
    );
    data.sessions = sessions;
    data.direct_terminal = true;
    data.failing_answers = vec!["q-failed".into()];
}
