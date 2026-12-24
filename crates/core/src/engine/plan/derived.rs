//! What Core sees of an agent by itself, for one that stated nothing: its step list, its
//! subagents, and what happens to its work afterwards. A step still to come is shown only when it
//! is certain to come.

use super::after::{After, Release};
use super::{step, text, ENDED};
use chrono::{DateTime, Utc};
use switchyard_proto::{
    CheckState, MergeState, PlanLink, PlanLinkKind, PlanState, PlanStep, ProgressList, PullRequest,
    PullState, Session, SessionState, StepSource, StepState, Worker, WorkerKind, WorkerState,
};

/// Titles and notes that are cut to this.
const TITLE: usize = 200;
const NOTE: usize = 500;

/// What is known of one agent.
pub(super) struct Observed {
    pub session: Session,
    pub lists: Vec<ProgressList>,
    pub activity: Option<String>,
    /// As they were last read.
    pub workers: Vec<Worker>,
    pub pull: Option<PullRequest>,
    pub after: Option<After>,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Doing {
    Works,
    WaitsForYou,
    Ended,
}

pub(super) fn doing(state: SessionState) -> Doing {
    match state {
        SessionState::Preparing | SessionState::Running => Doing::Works,
        SessionState::WaitingOnMe => Doing::WaitsForYou,
        SessionState::Review | SessionState::Done | SessionState::Failed => Doing::Ended,
    }
}

fn own(seen: &Observed, id: String, title: &str, state: PlanState, source: StepSource) -> PlanStep {
    let mut step = step(id, text::cut(title, TITLE), state, source);
    step.session_id = Some(seen.session.id.clone());
    step
}

/// The steps of a list. One in progress of an agent that does not work is not said to run.
fn listed(seen: &Observed, list: &ProgressList, by: Option<&str>, steps: &mut Vec<PlanStep>) {
    let prefix = match by {
        Some(_) => format!("l:{}:", list.worker),
        None => "l:".to_string(),
    };
    for item in &list.steps {
        let state = match (item.state, doing(seen.session.state)) {
            (StepState::Done, _) => PlanState::Done,
            (StepState::Pending, _) | (StepState::InProgress, Doing::Ended) => PlanState::Todo,
            (StepState::InProgress, Doing::Works) => PlanState::Running,
            (StepState::InProgress, Doing::WaitsForYou) => PlanState::Waiting,
        };
        let base = format!("{prefix}{}", text::cut(&item.text, TITLE));
        let mut id = base.clone();
        let mut n = 1;
        while steps.iter().any(|s| s.id == id) {
            n += 1;
            id = format!("{base}#{n}");
        }
        let mut step = own(seen, id, &item.text, state, StepSource::List);
        step.by = by.map(|by| text::cut(by, TITLE));
        if state == PlanState::Waiting {
            step.waiting_for = Some("you".into());
        }
        steps.push(step);
    }
}

fn whole_work(seen: &Observed) -> PlanStep {
    let session = &seen.session;
    let state = match session.state {
        SessionState::Preparing | SessionState::Running => PlanState::Running,
        SessionState::WaitingOnMe => PlanState::Waiting,
        SessionState::Review | SessionState::Done => PlanState::Done,
        SessionState::Failed => PlanState::Failed,
    };
    let title = "The agent's work";
    let mut step = own(seen, "work".into(), title, state, StepSource::Session);
    step.note = match state {
        PlanState::Failed => session.failure_reason.as_deref(),
        PlanState::Running => seen.activity.as_deref(),
        _ => None,
    }
    .map(|note| text::cut(note, NOTE));
    if state == PlanState::Waiting {
        step.waiting_for = Some("you".into());
    }
    step
}

/// Each subagent at work is a step; the ended ones are one line together.
fn workers(seen: &Observed, steps: &mut Vec<PlanStep>) {
    let mut over = Vec::new();
    let mut failed = 0;
    let mut last: Option<DateTime<Utc>> = None;
    for worker in &seen.workers {
        let kind = match worker.kind {
            WorkerKind::Subagent => "Subagent",
            WorkerKind::Command => "Command",
            WorkerKind::Main => continue,
        };
        let state = match worker.state {
            WorkerState::Running => PlanState::Running,
            WorkerState::Waiting => PlanState::Waiting,
            WorkerState::Done | WorkerState::Failed | WorkerState::Stopped => {
                failed += u32::from(worker.state == WorkerState::Failed);
                last = last.max(worker.ended_at);
                over.push(kind);
                continue;
            }
        };
        let title = format!("{kind}: {}", worker.title);
        let id = format!("w:{}", worker.id);
        let mut step = own(seen, id, &title, state, StepSource::Worker);
        step.worker = Some(worker.id.clone());
        step.by = Some(text::cut(&worker.title, TITLE));
        step.since = worker.started_at;
        step.note = worker.activity.as_deref().map(|a| text::cut(a, NOTE));
        steps.push(step);
    }
    if over.is_empty() {
        return;
    }
    let what = match (over.iter().all(|k| *k == "Subagent"), over.len()) {
        (true, 1) => "subagent",
        (true, _) => "subagents",
        (false, 1) => "background task",
        (false, _) => "background tasks",
    };
    let mut title = format!("{} {what} finished", over.len());
    if failed > 0 {
        title += &format!(", {failed} failed");
    }
    let state = match failed as usize == over.len() {
        true => PlanState::Failed,
        false => PlanState::Done,
    };
    let mut step = own(seen, ENDED.into(), &title, state, StepSource::Worker);
    step.since = last;
    steps.push(step);
}

/// The checks of a pull request as one step; None when it has none.
pub(super) fn checks(seen: &Observed, pull: &PullRequest) -> Option<PlanStep> {
    if pull.checks.is_empty() {
        return None;
    }
    let in_state = |wanted: CheckState| pull.checks.iter().filter(move |c| c.state == wanted);
    let failed: Vec<&str> = in_state(CheckState::Failed)
        .map(|c| c.name.as_str())
        .collect();
    let busy = in_state(CheckState::Running).chain(in_state(CheckState::Queued));
    let state = if !failed.is_empty() {
        PlanState::Failed
    } else if busy.count() > 0 {
        PlanState::Running
    } else {
        PlanState::Done
    };
    let mut step = own(seen, "checks".into(), "Checks", state, StepSource::Check);
    let first = in_state(CheckState::Failed).next();
    step.note =
        (!failed.is_empty()).then(|| text::cut(&format!("{} failed", failed.join(", ")), NOTE));
    step.link = Some(PlanLink {
        kind: PlanLinkKind::Check,
        text: first.map_or("Checks".into(), |c| text::cut(&c.name, TITLE)),
        url: first
            .and_then(|c| c.url.clone())
            .or_else(|| Some(format!("{}/checks", pull.url))),
    });
    Some(step)
}

pub(super) fn pull_link(pull: &PullRequest) -> PlanLink {
    PlanLink {
        kind: PlanLinkKind::Pull,
        text: format!("#{}", pull.number),
        url: Some(pull.url.clone()),
    }
}

/// The pull request, its checks and its merge.
fn after_the_work(seen: &Observed, steps: &mut Vec<PlanStep>) {
    let Some(pull) = &seen.pull else { return };
    let number = pull.number;
    let state = match pull.state {
        PullState::Draft => PlanState::Running,
        PullState::Open | PullState::Merged => PlanState::Done,
        PullState::Closed => PlanState::Skipped,
    };
    let title = format!("Pull request #{number}");
    let mut opened = own(seen, "pull".into(), &title, state, StepSource::Pull);
    opened.link = Some(pull_link(pull));
    steps.push(opened);
    if pull.state == PullState::Closed {
        return;
    }
    steps.extend(checks(seen, pull));
    let (title, state) = match (pull.state, pull.merge_state) {
        (PullState::Merged, _) => ("Merged", PlanState::Done),
        (_, Some(MergeState::Ready)) => ("Merge", PlanState::Waiting),
        _ => ("Merge", PlanState::Todo),
    };
    let mut merge = own(seen, "merge".into(), title, state, StepSource::Pull);
    merge.link = Some(pull_link(pull));
    if state == PlanState::Waiting {
        merge.waiting_for = Some("you".into());
    }
    steps.push(merge);
    if pull.state == PullState::Merged {
        tagged(seen, steps);
    }
}

pub(super) fn release_link(release: &Release) -> PlanLink {
    PlanLink {
        kind: PlanLinkKind::Release,
        text: release.tag.clone(),
        url: Some(release.url.clone()),
    }
}

/// The first tag that holds the merge, and its release.
fn tagged(seen: &Observed, steps: &mut Vec<PlanStep>) {
    let Some(after) = &seen.after else { return };
    let Some(tag) = after.holding.first() else {
        return;
    };
    let title = format!("Tag {tag}");
    let mut step = own(seen, "tag".into(), &title, PlanState::Done, StepSource::Tag);
    step.link = Some(PlanLink {
        kind: PlanLinkKind::Tag,
        text: text::cut(tag, TITLE),
        url: None,
    });
    steps.push(step);
    if let Some(release) = after.releases.iter().find(|r| r.tag == *tag) {
        let title = format!("Release {tag}");
        let state = PlanState::Done;
        let mut step = own(seen, "release".into(), &title, state, StepSource::Release);
        step.link = Some(release_link(release));
        steps.push(step);
    }
}

/// The steps of an agent that stated nothing.
pub(super) fn steps(seen: &Observed) -> Vec<PlanStep> {
    let mut steps = Vec::new();
    let main = seen.lists.iter().find(|l| l.worker == "main");
    if let Some(list) = main {
        listed(seen, list, None, &mut steps);
    }
    // Without a list, or when the agent failed whatever its list says.
    if main.is_none() || seen.session.state == SessionState::Failed {
        steps.push(whole_work(seen));
    }
    if doing(seen.session.state) != Doing::Ended {
        for list in seen.lists.iter().filter(|l| l.worker != "main") {
            if list.steps.iter().any(|s| s.state != StepState::Done) {
                let by = list.role.as_deref().unwrap_or("a subagent");
                listed(seen, list, Some(by), &mut steps);
            }
        }
    }
    workers(seen, &mut steps);
    after_the_work(seen, &mut steps);
    steps
}
