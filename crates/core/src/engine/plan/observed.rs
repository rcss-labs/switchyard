//! What is observed wins over what is said: a stated step that names a pull request or a subagent
//! takes its state from there, and the agent's word stays beside it where the two differ.

use super::derived::{doing, pull_link, Doing, Observed};
use super::{derived, text};
use switchyard_proto::{
    MergeState, PlanLink, PlanLinkKind, PlanSaid, PlanState, PlanStep, PullRef, PullRequest,
    PullState, StatedStep, StepSource, Worker, WorkerKind, WorkerState,
};

const NOTE: usize = 500;

/// The pull request that a step names: the agent's own, or one that Core follows for another
/// agent. A number means one of the agent's repository.
fn named<'a>(
    pull: &PullRef,
    agent: &'a Observed,
    all: &'a [Observed],
) -> Option<(&'a Observed, &'a PullRequest)> {
    let same_repository = |other: &&Observed| {
        other.session.host == agent.session.host
            && other.session.repo_path.is_some()
            && other.session.repo_path == agent.session.repo_path
    };
    let candidates = std::iter::once(agent).chain(all.iter());
    let found = |a: &'a Observed| Some((a, a.pull.as_ref()?));
    match pull {
        PullRef::Number(number) => candidates
            .filter(|a| a.session.id == agent.session.id || same_repository(a))
            .filter_map(found)
            .find(|(_, p)| p.number == *number),
        PullRef::Url(url) => {
            let url = url.trim_end_matches('/');
            candidates
                .filter_map(found)
                .find(|(_, p)| p.url.eq_ignore_ascii_case(url))
        }
    }
}

fn from_pull(step: &mut PlanStep, of: &Observed, pull: &PullRequest) {
    step.link = Some(pull_link(pull));
    let checks = derived::checks(of, pull);
    let checked = |wanted| checks.as_ref().filter(|c| c.state == wanted);
    let (state, source) = match pull.state {
        PullState::Merged => (PlanState::Done, StepSource::Pull),
        PullState::Closed => {
            step.note = Some("Closed without a merge".into());
            (PlanState::Failed, StepSource::Pull)
        }
        _ => {
            if let Some(failed) = checked(PlanState::Failed) {
                step.note = failed.note.clone();
                (PlanState::Failed, StepSource::Check)
            } else if checked(PlanState::Running).is_some() {
                (PlanState::Running, StepSource::Check)
            } else {
                match (pull.state, pull.merge_state) {
                    (PullState::Draft, _) => (PlanState::Running, StepSource::Pull),
                    (_, Some(MergeState::Ready)) => {
                        step.waiting_for = Some("you".into());
                        (PlanState::Waiting, StepSource::Pull)
                    }
                    (_, Some(MergeState::ReviewMissing)) => {
                        step.waiting_for = Some("review".into());
                        (PlanState::Waiting, StepSource::Pull)
                    }
                    // Nothing that says where the step stands.
                    _ => return,
                }
            }
        }
    };
    step.state = state;
    step.source = source;
}

/// The newest subagent of that name.
fn worker<'a>(by: &str, agent: &'a Observed) -> Option<&'a Worker> {
    let by = by.to_lowercase();
    agent
        .workers
        .iter()
        .filter(|w| w.kind != WorkerKind::Main && text::plain(&w.title).to_lowercase() == by)
        .max_by_key(|w| w.started_at)
}

fn from_worker(step: &mut PlanStep, worker: &Worker) {
    step.worker = Some(worker.id.clone());
    let state = match worker.state {
        WorkerState::Running => PlanState::Running,
        WorkerState::Waiting => PlanState::Waiting,
        WorkerState::Done => PlanState::Done,
        WorkerState::Failed => PlanState::Failed,
        WorkerState::Stopped => return,
    };
    step.state = state;
    step.source = StepSource::Worker;
    if let Some(note) = worker.activity.as_deref().filter(|_| step.note.is_none()) {
        step.note = Some(text::cut(note, NOTE));
    }
}

/// A step that names a release or a tag. A tag made before the agent's merge does not do.
fn from_tags(step: &mut PlanStep, stated: &StatedStep, agent: &Observed) {
    let Some(after) = &agent.after else { return };
    let (found, source) = if let Some(wanted) = &stated.release {
        let release = after
            .releases
            .iter()
            .find(|r| r.tag == *wanted || r.name == *wanted);
        step.link = release.map(derived::release_link);
        (release.is_some(), StepSource::Release)
    } else {
        let wanted = stated.tag.as_deref().unwrap_or_default();
        let there = match after.commit {
            Some(_) => &after.holding,
            None => &after.present,
        };
        let found = there.iter().any(|t| t == wanted);
        step.link = found.then(|| PlanLink {
            kind: PlanLinkKind::Tag,
            text: wanted.to_string(),
            url: None,
        });
        (found, StepSource::Tag)
    };
    if found {
        step.state = PlanState::Done;
        step.source = source;
    } else if step.state == PlanState::Done {
        // Said to be done, and it is not there.
        step.state = PlanState::Todo;
        step.source = source;
    }
}

/// Puts what is seen beside what `stated` says.
pub(super) fn observe(
    step: &mut PlanStep,
    stated: &StatedStep,
    said: Option<&PlanSaid>,
    agent: &Observed,
    all: &[Observed],
) {
    if stated.release.is_some() || stated.tag.is_some() {
        from_tags(step, stated, agent);
    } else if let Some((of, pull)) = stated.pull.as_ref().and_then(|p| named(p, agent, all)) {
        from_pull(step, of, pull);
    } else if !matches!(stated.state, PlanState::Todo | PlanState::Skipped) {
        // One still to come is not the earlier work of a subagent of that name.
        if let Some(worker) = stated.by.as_deref().and_then(|by| worker(by, agent)) {
            from_worker(step, worker);
        }
    }
    // Only the agent's word says that it runs, and the agent does not work.
    step.stale = step.source == StepSource::Stated
        && matches!(step.state, PlanState::Running | PlanState::Waiting)
        && doing(agent.session.state) != Doing::Works;
    if step.stale || step.state != stated.state {
        step.said = said.cloned();
    }
}
