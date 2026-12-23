//! Made-up workers for the fake Core: 5 in `ag-docdb`, 40 in `ag-certs`, a thousand in `ag-flaky`,
//! none in the others; the logs of `ag-done` are not understood.

use chrono::{DateTime, Duration, Utc};
use switchyard_proto::{
    Session, SessionState, Worker, WorkerDetail, WorkerKind, WorkerState, WorkerStep, Workers,
};

const SONNET: &str = "claude-sonnet-5-6";
const HAIKU: &str = "claude-haiku-5-5";

struct Made {
    now: DateTime<Utc>,
    out: Vec<Worker>,
}

impl Made {
    /// `began` and `ended` are seconds ago.
    #[allow(clippy::too_many_arguments)]
    fn add(
        &mut self,
        id: &str,
        title: &str,
        parent: &str,
        kind: WorkerKind,
        model: &str,
        state: WorkerState,
        (began, ended): (i64, Option<i64>),
        activity: Option<&str>,
    ) {
        let command = kind == WorkerKind::Command;
        self.out.push(Worker {
            id: id.into(),
            parent: Some(parent.into()),
            kind,
            title: title.into(),
            role: (!command).then(|| "general-purpose".into()),
            model: (!command).then(|| model.into()),
            state,
            started_at: Some(self.now - Duration::seconds(began)),
            ended_at: ended.map(|s| self.now - Duration::seconds(s)),
            activity: activity.map(str::to_string),
        });
    }
}

pub fn sample_workers(session: &Session, now: DateTime<Utc>) -> Workers {
    use WorkerKind::{Command, Subagent};
    use WorkerState::{Done, Failed, Running, Stopped, Waiting};
    if session.id == "ag-done" {
        return Workers {
            supported: false,
            workers: vec![],
        };
    }
    let main_state = match session.state {
        SessionState::WaitingOnMe => Waiting,
        SessionState::Running | SessionState::Preparing => Running,
        _ => Stopped,
    };
    let mut made = Made {
        now,
        out: vec![Worker {
            id: "main".into(),
            parent: None,
            kind: WorkerKind::Main,
            title: "Main agent".into(),
            role: None,
            model: Some("claude-opus-5-6".into()),
            state: main_state,
            started_at: Some(session.created_at),
            ended_at: None,
            activity: (main_state == Running).then(|| "Running tests".into()),
        }],
    };
    match session.id.as_str() {
        "ag-docdb" => {
            let t = (372, None);
            made.add(
                "a1",
                "Side panel",
                "main",
                Subagent,
                SONNET,
                Running,
                t,
                Some("Editing a file"),
            );
            let t = (340, Some(278));
            made.add(
                "a2",
                "Read the code",
                "main",
                Subagent,
                HAIKU,
                Done,
                t,
                None,
            );
            let t = (128, None);
            made.add(
                "c1",
                "CI checks",
                "main",
                Command,
                "",
                Running,
                t,
                Some("Running"),
            );
            let t = (40, None);
            made.add(
                "a3",
                "Check pictures",
                "a1",
                Subagent,
                HAIKU,
                Running,
                t,
                Some("Reading a picture"),
            );
        }
        "ag-certs" => {
            const JOBS: [&str; 8] = [
                "Map the retry paths",
                "Read the client",
                "Write the failing test",
                "Check the backoff",
                "Review the diff",
                "Run the linter",
                "Update the docs",
                "Trace a timeout",
            ];
            const STATES: [WorkerState; 10] = [
                Done, Done, Running, Done, Failed, Done, Stopped, Running, Waiting, Done,
            ];
            for i in 1..=40i64 {
                let state = STATES[i as usize % STATES.len()];
                let title = if i == 3 {
                    "Investigate why the retry test fails only when the whole suite runs on a slow machine and write down every cause found".to_string()
                } else {
                    format!("{} {i}", JOBS[i as usize % JOBS.len()])
                };
                let parent = if i <= 7 {
                    "main".to_string()
                } else {
                    format!("w{}", (i - 8) % 7 + 1)
                };
                let began = 900 - i * 20;
                let live = state == Running || state == Waiting;
                made.add(
                    &format!("w{i}"),
                    &title,
                    &parent,
                    if i % 9 == 0 { Command } else { Subagent },
                    if i % 2 == 0 { HAIKU } else { SONNET },
                    state,
                    (began, (!live).then_some(began - 75)),
                    (state == Running)
                        .then_some("Searching the code for every place that retries a request"),
                );
            }
        }
        // What real sessions hold: a thousand, most of them finished commands, a few running, some deep.
        "ag-flaky" => {
            for i in 1..=999i64 {
                let running = [200, 600, 990, 995].contains(&i);
                let parent = match i {
                    995 => "w994".to_string(),
                    994 => "w10".to_string(),
                    _ if i % 97 == 0 => format!("w{}", i - 1),
                    _ => "main".to_string(),
                };
                let agent = i == 10 || i == 994 || (running && i != 600);
                let title = if agent {
                    format!("Check service {i}")
                } else {
                    format!("cargo test -p crate_{}", i % 13)
                };
                let began = 3000 - i * 2;
                made.add(
                    &format!("w{i}"),
                    &title,
                    &parent,
                    if agent { Subagent } else { Command },
                    SONNET,
                    if running { Running } else { Done },
                    (began, (!running).then_some(began - 9)),
                    running.then_some("Running the tests"),
                );
            }
        }
        _ => {}
    }
    let mut workers = made.out;
    // Like Core: nothing runs inside an agent that does not.
    if main_state == Stopped {
        for w in workers
            .iter_mut()
            .filter(|w| matches!(w.state, Running | Waiting))
        {
            w.state = Stopped;
            w.activity = None;
        }
    }
    Workers {
        supported: true,
        workers,
    }
}

pub fn sample_worker_detail(worker: &Worker) -> WorkerDetail {
    let last = worker.activity.as_deref().unwrap_or("Wrote a short report");
    let steps = [
        "Read the plan",
        "Searched for \"retry\" in the sources",
        "Read retry_policy.rs",
        "Ran the tests: 2 failed",
        "Edited retry_policy.rs",
        "Ran the tests again",
        last,
    ];
    let from = worker.started_at.unwrap_or_default();
    WorkerDetail {
        task: Some(format!(
            "{}.\n\nWork only in the worktree of this task. Write the failing test first, then make it pass, and report what you changed and what you could not check.",
            worker.title
        )),
        steps: steps
            .iter()
            .enumerate()
            .map(|(i, text)| WorkerStep {
                at: Some(from + Duration::seconds(21 * i as i64)),
                text: text.to_string(),
            })
            .collect(),
    }
}
