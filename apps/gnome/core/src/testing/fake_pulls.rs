//! `pulls.*` of the fake Core: what a test puts here is what is answered.

use serde_json::{json, Value};
use std::collections::BTreeMap;
use switchyard_proto::*;

#[derive(Debug, Default)]
pub struct FakePulls {
    pub views: BTreeMap<String, PullView>,
    /// By check.
    pub logs: BTreeMap<String, CheckLog>,
    /// What `pulls.send` answers with; None is a paste and Enter.
    pub send: Option<PullSend>,
    /// What the next `pulls.*` call fails with.
    pub failure: Option<(i64, String)>,
}

impl FakePulls {
    /// The sample: the pull request of `id`, with the log of its failed check.
    pub fn sample(id: &str, failing: bool) -> FakePulls {
        let mut pulls = FakePulls::default();
        pulls.views.insert(id.into(), sample_pull(id, failing));
        pulls.logs.insert(
            "c1".into(),
            CheckLog {
                check_id: "c1".into(),
                step: Some("cargo clippy".into()),
                text: "Compiling shop-api v0.4.0 (/home/runner/work/shop-api)\nerror: unused variable: `total`\n  --> src/upload.rs:44:9\n   |\n44 |     let total = file.len();\n   |         ^^^^^ help: prefix it with an underscore: `_total`\n   |\n   = note: `-D unused-variables` implied by `-D warnings`\nerror: could not compile `shop-api` (lib) due to 1 previous error\nError: Process completed with exit code 101.".into(),
                truncated: true,
            },
        );
        pulls
    }

    pub(super) fn answer(
        &mut self,
        method_name: &str,
        params: &Value,
        sessions: &mut [Session],
        events: &mut Vec<Event>,
    ) -> Result<Value, (i64, String)> {
        if let Some(failure) = self.failure.take() {
            return Err(failure);
        }
        let id = params["id"].as_str().unwrap_or_default().to_string();
        if !sessions.iter().any(|s| s.id == id) {
            return Err((error_code::NOT_FOUND, "no such agent".into()));
        }
        let mut view = self.views.get(&id).cloned().unwrap_or(PullView {
            session_id: id.clone(),
            pull: None,
            problem: None,
        });
        let conflict = |why: &str| Err((error_code::CONFLICT, why.to_string()));
        match method_name {
            method::PULLS_GET => {}
            method::PULLS_LOG => {
                let check = params["check_id"].as_str().unwrap_or_default();
                return match self.logs.get(check) {
                    Some(log) => Ok(json!(log)),
                    None => Err((error_code::NOT_FOUND, "no such check".into())),
                };
            }
            method::PULLS_SEND => {
                return Ok(json!(self.send.clone().unwrap_or(PullSend {
                    text: "Check failed: Lint".into(),
                    steps: vec![
                        Step::Paste("Check failed: Lint".into()),
                        Step::Key("enter".into()),
                    ],
                    continued: false,
                })))
            }
            method::PULLS_SET_URL => match params["url"].as_str().filter(|u| !u.is_empty()) {
                None => view.pull = None,
                Some(url) if url.starts_with("https://github.com/") && url.contains("/pull/") => {
                    let mut pull = sample_pull(&id, false).pull.expect("a sample");
                    pull.url = url.into();
                    view.pull = Some(pull);
                }
                Some(_) => {
                    return Err((
                        error_code::INVALID_PARAMS,
                        "not the address of a GitHub pull request".into(),
                    ))
                }
            },
            method::PULLS_READY => match &mut view.pull {
                Some(pull) if params["url"].as_str().is_some_and(|u| u != pull.url) => {
                    return conflict("the pull request is another now")
                }
                Some(pull) if pull.state == PullState::Draft => pull.state = PullState::Open,
                _ => return conflict("it is not a draft"),
            },
            method::PULLS_MERGE => match &mut view.pull {
                Some(pull) if params["head_sha"] == pull.head_sha.as_str() => {
                    pull.state = PullState::Merged;
                    pull.merge_state = None;
                }
                _ => return conflict("the pull request has another commit now"),
            },
            _ => return Err((error_code::METHOD_NOT_FOUND, "method not found".into())),
        }
        // Core keeps the address with the agent.
        if method_name == method::PULLS_SET_URL {
            if let Some(session) = sessions.iter_mut().find(|s| s.id == id) {
                session.pr_url = view.pull.as_ref().map(|p| p.url.clone());
                events.push(Event::SessionChanged(session.clone()));
            }
        }
        if method_name != method::PULLS_GET {
            if let Some(pull) = &mut view.pull {
                pull.fetched_at = chrono::Utc::now();
            }
            self.views.insert(id, view.clone());
            events.push(Event::PullRequestChanged(Box::new(view.clone())));
        }
        Ok(json!(view))
    }
}

/// An invented pull request: failing, with a check still running and one comment; or all green.
pub fn sample_pull(session_id: &str, failing: bool) -> PullView {
    let check = |id: &str, name: &str, state: CheckState, seconds: Option<u64>| PullCheck {
        id: id.into(),
        name: name.into(),
        state,
        duration_seconds: seconds,
        url: (id == "c1").then(|| "https://github.com/acme/shop-api/runs/1".into()),
        text: String::new(),
        has_log: true,
    };
    let (lint, browser) = if failing {
        (CheckState::Failed, CheckState::Running)
    } else {
        (CheckState::Passed, CheckState::Passed)
    };
    let threads = if failing {
        vec![ReviewThread {
            id: "t1".into(),
            path: "src/upload.rs".into(),
            line: Some(43),
            outdated: false,
            url: Some("https://github.com/acme/shop-api/pull/415#discussion_r1".into()),
            comments: vec![ReviewComment {
                author: "dana-levi".into(),
                body: "Send a part again when it fails. Three tries are enough.".into(),
                at: Some(chrono::Utc::now() - chrono::Duration::minutes(15)),
            }],
        }]
    } else {
        vec![]
    };
    PullView {
        session_id: session_id.into(),
        pull: Some(PullRequest {
            url: "https://github.com/acme/shop-api/pull/415".into(),
            repo: "acme/shop-api".into(),
            number: 415,
            title: "Send large files in parts".into(),
            state: PullState::Open,
            branch: "switchyard/shop-61-upload-parts".into(),
            base_branch: "main".into(),
            head_sha: "4f2a9c1".into(),
            from_fork: false,
            merge_state: Some(if failing {
                MergeState::Blocked
            } else {
                MergeState::Ready
            }),
            checks: vec![
                check("c1", "Lint", lint, Some(41)),
                check("c2", "Unit tests", CheckState::Passed, Some(127)),
                check("c3", "Build", CheckState::Passed, Some(191)),
                check("c4", "Browser tests", browser, (!failing).then_some(312)),
            ],
            threads,
            changes_requested: false,
            merge_methods: vec![MergeMethod::Squash, MergeMethod::Merge],
            fetched_at: chrono::Utc::now(),
            notes: vec![],
        }),
        problem: None,
    }
}
