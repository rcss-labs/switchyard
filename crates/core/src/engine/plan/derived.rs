//! What Core sees of an agent by itself, for one that stated nothing: its step list, its
//! subagents, and what happens to its work afterwards. A step still to come is shown only when it
//! is certain to come.

use super::after::{Record, Release, Repo};
use super::{step, text, ENDED};
use chrono::{DateTime, Utc};
use std::collections::HashSet;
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
    /// The present pull request of the agent.
    pub pull: Option<Record>,
    /// Those it had before, in that order.
    pub earlier: Vec<Record>,
    /// What was read of its repository.
    pub repo: Repo,
    /// The `owner/name` on GitHub of its own repository, when known.
    pub home: Option<String>,
}

/// What stated steps speak of: it is not shown a second time.
#[derive(Default)]
pub(super) struct Tied {
    /// Addresses of pull requests.
    pub pulls: HashSet<String>,
    pub tags: HashSet<String>,
    pub releases: HashSet<String>,
    pub workers: HashSet<String>,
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
    at_work(seen, &HashSet::new(), steps);
    ended(seen, &HashSet::new(), steps);
}

fn kind(worker: &Worker) -> Option<&'static str> {
    match worker.kind {
        WorkerKind::Subagent => Some("Subagent"),
        WorkerKind::Command => Some("Command"),
        WorkerKind::Main => None,
    }
}

fn at_work(seen: &Observed, tied: &HashSet<String>, steps: &mut Vec<PlanStep>) {
    for worker in seen.workers.iter().filter(|w| !tied.contains(&w.id)) {
        let Some(kind) = kind(worker) else { continue };
        let state = match worker.state {
            WorkerState::Running => PlanState::Running,
            WorkerState::Waiting => PlanState::Waiting,
            WorkerState::Done | WorkerState::Failed | WorkerState::Stopped => continue,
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
}

/// The ended subagents as one line.
fn ended(seen: &Observed, tied: &HashSet<String>, steps: &mut Vec<PlanStep>) {
    let mut over = Vec::new();
    let mut failed = 0;
    let mut names = Vec::new();
    let mut last: Option<DateTime<Utc>> = None;
    for worker in seen.workers.iter().filter(|w| !tied.contains(&w.id)) {
        let Some(kind) = kind(worker) else { continue };
        if !matches!(worker.state, WorkerState::Running | WorkerState::Waiting) {
            if worker.state == WorkerState::Failed {
                failed += 1;
                names.push(worker.title.as_str());
            }
            last = last.max(worker.ended_at);
            over.push(kind);
        }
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
    step.note = (failed > 0).then(|| text::cut(&format!("Failed: {}", names.join(", ")), NOTE));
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

/// `home` is the agent's own repository: one of another says which.
pub(super) fn pull_link(pull: &PullRequest, home: Option<&str>) -> PlanLink {
    let number = pull.number;
    let text = match home.is_some_and(|home| !home.eq_ignore_ascii_case(&pull.repo)) {
        true => format!("{}#{number}", pull.repo),
        false => format!("#{number}"),
    };
    PlanLink {
        kind: PlanLinkKind::Pull,
        text,
        url: Some(pull.url.clone()),
    }
}

/// An id of a step about a pull request, by its number; two repositories can share one.
fn pull_id(steps: &[PlanStep], what: &str, pull: &PullRequest) -> String {
    let id = format!("{what}:{}", pull.number);
    match steps.iter().any(|s| s.id == id) {
        true => format!("{what}:{}#{}", pull.repo, pull.number),
        false => id,
    }
}

/// The first tag that holds the merge.
fn first_tag<'a>(seen: &'a Observed, record: &Record) -> Option<&'a String> {
    seen.repo.holding.get(record.commit.as_ref()?)?.first()
}

/// A pull request that the agent has left behind, as one line.
fn earlier(seen: &Observed, record: &Record, steps: &mut Vec<PlanStep>) {
    let pull = &record.pull;
    let (how, state) = match pull.state {
        PullState::Merged => ("merged", PlanState::Done),
        PullState::Closed => ("closed", PlanState::Skipped),
        PullState::Open | PullState::Draft => ("still open", PlanState::Todo),
    };
    let mut title = format!("Pull request #{}: {how}", pull.number);
    if let Some(tag) = first_tag(seen, record) {
        title += &format!(", {tag}");
    }
    let id = pull_id(steps, "pull", pull);
    let mut step = own(seen, id, &title, state, StepSource::Pull);
    step.link = Some(pull_link(pull, seen.home.as_deref()));
    steps.push(step);
}

/// The pull requests, the present one's checks and merge, and what became of it.
fn after_the_work(seen: &Observed, tied: &Tied, steps: &mut Vec<PlanStep>) {
    let untied = |r: &&Record| !tied.pulls.contains(&r.pull.url);
    for record in seen.earlier.iter().filter(untied) {
        earlier(seen, record, steps);
    }
    let Some(record) = &seen.pull else { return };
    let pull = &record.pull;
    if untied(&record) {
        let number = pull.number;
        let state = match pull.state {
            PullState::Draft => PlanState::Running,
            PullState::Open | PullState::Merged => PlanState::Done,
            PullState::Closed => PlanState::Skipped,
        };
        let title = format!("Pull request #{number}");
        let id = pull_id(steps, "pull", pull);
        let mut opened = own(seen, id, &title, state, StepSource::Pull);
        opened.link = Some(pull_link(pull, seen.home.as_deref()));
        steps.push(opened);
        if pull.state == PullState::Closed {
            return;
        }
        if let Some(mut checks) = checks(seen, pull) {
            checks.id = pull_id(steps, "checks", pull);
            steps.push(checks);
        }
        let (title, state) = match (pull.state, pull.merge_state) {
            (PullState::Merged, _) => ("Merged", PlanState::Done),
            (_, Some(MergeState::Ready)) => ("Merge", PlanState::Waiting),
            _ => ("Merge", PlanState::Todo),
        };
        let id = pull_id(steps, "merge", pull);
        let mut merge = own(seen, id, title, state, StepSource::Pull);
        merge.link = Some(pull_link(pull, seen.home.as_deref()));
        if state == PlanState::Waiting {
            merge.waiting_for = Some("you".into());
        }
        steps.push(merge);
    }
    if pull.state == PullState::Merged {
        tagged(seen, record, tied, steps);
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
fn tagged(seen: &Observed, record: &Record, tied: &Tied, steps: &mut Vec<PlanStep>) {
    let Some(tag) = first_tag(seen, record) else {
        return;
    };
    if !tied.tags.contains(tag) {
        let id = format!("tag:{tag}");
        let title = format!("Tag {tag}");
        let mut step = own(seen, id, &title, PlanState::Done, StepSource::Tag);
        step.link = Some(PlanLink {
            kind: PlanLinkKind::Tag,
            text: text::cut(tag, TITLE),
            url: None,
        });
        steps.push(step);
    }
    let release = seen.repo.releases.iter().find(|r| r.tag == *tag);
    if let Some(release) = release {
        if !tied.releases.contains(&release.tag) && !tied.releases.contains(&release.name) {
            let id = format!("release:{tag}");
            let title = format!("Release {tag}");
            let state = PlanState::Done;
            let mut step = own(seen, id, &title, state, StepSource::Release);
            step.link = Some(release_link(release));
            steps.push(step);
        }
    }
}

/// What Core sees of an agent that stated a plan, and that no step of it speaks of.
pub(super) fn untied(seen: &Observed, tied: &Tied) -> Vec<PlanStep> {
    let mut steps = Vec::new();
    at_work(seen, &tied.workers, &mut steps);
    ended(seen, &tied.workers, &mut steps);
    after_the_work(seen, tied, &mut steps);
    steps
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
    after_the_work(seen, &Tied::default(), &mut steps);
    steps
}
