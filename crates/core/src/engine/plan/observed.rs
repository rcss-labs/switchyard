//! What is observed wins over what is said: a stated step that names a pull request or a subagent
//! takes its state from there, and the agent's word stays beside it where the two differ.

use super::after::{self, Record, Repo};
use super::derived::{doing, pull_link, Doing, Observed};
use super::{derived, text};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use switchyard_intake::pulls::PullRef as Address;
use switchyard_proto::{
    MergeState, PlanLink, PlanLinkKind, PlanSaid, PlanState, PlanStep, PullRef, PullRequest,
    PullState, SessionState, StatedGroup, StatedPlan, StatedStep, StepSource, Worker, WorkerKind,
    WorkerState,
};

const NOTE: usize = 500;

/// The pull requests that are known, and the repositories they are of.
pub(super) struct Records<'a> {
    pulls: &'a BTreeMap<String, Record>,
    /// By repository of an agent: the names it has on GitHub.
    slugs: HashMap<String, BTreeSet<String>>,
}

impl<'a> Records<'a> {
    pub fn new(
        pulls: &'a BTreeMap<String, Record>,
        repos: &BTreeMap<String, Repo>,
        all: &[Observed],
    ) -> Self {
        let mut slugs: HashMap<String, BTreeSet<String>> = HashMap::new();
        for agent in all {
            let Some(key) = after::repo_key(&agent.session) else {
                continue;
            };
            let names = slugs.entry(key.clone()).or_default();
            let own = agent.pull.iter().chain(&agent.earlier);
            names.extend(own.map(|r| r.pull.repo.clone()));
            names.extend(repos.get(&key).and_then(|r| r.slug.clone()));
        }
        Self { pulls, slugs }
    }

    /// The `owner/name` on GitHub of the agent's repository.
    pub fn slug(&self, agent: &Observed) -> Option<String> {
        let own = agent.pull.iter().chain(&agent.earlier).next();
        own.map(|r| r.pull.repo.clone()).or_else(|| {
            let key = after::repo_key(&agent.session)?;
            self.slugs.get(&key)?.first().cloned()
        })
    }

    /// The pull request that a step names. A number means one of the agent's repository.
    pub fn named(&self, pull: &PullRef, agent: &'a Observed) -> Option<&'a Record>
    where
        Self: 'a,
    {
        match pull {
            PullRef::Number(number) => {
                let mut own = agent.pull.iter().chain(&agent.earlier);
                own.find(|r| r.pull.number == *number).or_else(|| {
                    let slugs = self.slugs.get(&after::repo_key(&agent.session)?)?;
                    self.pulls
                        .values()
                        .find(|r| r.pull.number == *number && slugs.contains(&r.pull.repo))
                })
            }
            PullRef::Url(url) => {
                let url = url.trim_end_matches('/');
                self.pulls
                    .values()
                    .find(|r| r.pull.url.eq_ignore_ascii_case(url))
            }
        }
    }

    /// Where a pull request that is not known yet would be read.
    pub fn address(&self, pull: &PullRef, agent: &Observed) -> Option<Address> {
        match pull {
            PullRef::Number(number) => {
                let slug = self.slug(agent)?;
                Address::from_url(&format!("https://github.com/{slug}/pull/{number}"))
            }
            PullRef::Url(url) => Address::from_url(url),
        }
    }
}

pub(super) fn stated_pulls(plan: &StatedPlan) -> impl Iterator<Item = &PullRef> {
    let goals = plan.groups.iter().flat_map(|g| &g.goals);
    goals.flat_map(|g| &g.steps).filter_map(|s| s.pull.as_ref())
}

/// The merged pull requests that steps of the group name, with the commit of the merge: what a
/// tag or release of it has to hold.
pub(super) fn merged<'a, 'b>(
    records: &'b [&'a Record],
) -> impl Iterator<Item = &'a Record> + use<'a, 'b> {
    records
        .iter()
        .copied()
        .filter(|r| r.pull.state == PullState::Merged && r.commit.is_some())
}

/// The pull requests that steps of the group name. Those of another group say nothing of its
/// tags and releases.
pub(super) fn named_in<'a>(
    group: &StatedGroup,
    agent: &'a Observed,
    records: &'a Records<'a>,
) -> Vec<&'a Record> {
    let goals = group.goals.iter().flat_map(|g| &g.steps);
    goals
        .filter_map(|s| records.named(s.pull.as_ref()?, agent))
        .collect()
}

fn from_pull(step: &mut PlanStep, of: &Observed, pull: &PullRequest) {
    step.link = Some(pull_link(pull, of.home.as_deref()));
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

/// A step that names a release or a tag: done when that is there, unless a merged pull request
/// of its group is not in it, or none is merged and one is still open. A closed one says nothing.
fn from_tags(step: &mut PlanStep, stated: &StatedStep, agent: &Observed, named: &[&Record]) {
    let repo = &agent.repo;
    let wanted = stated.release.as_ref().or(stated.tag.as_ref());
    let wanted = wanted.map(String::as_str).unwrap_or_default();
    let release = stated
        .release
        .as_ref()
        .and_then(|_| repo.releases.iter().find(|r| r.is(wanted)));
    let (tag, source) = match &stated.release {
        Some(_) => (release.map(|r| r.tag.as_str()), StepSource::Release),
        None => {
            let there = repo.present.contains(wanted)
                || repo.holding.values().flatten().any(|t| t == wanted)
                || repo.releases.iter().any(|r| r.tag == wanted);
            (there.then_some(wanted), StepSource::Tag)
        }
    };
    let mut missing = None;
    match tag {
        // Not looked for yet: only the agent's word is there.
        None if !repo.looked.contains(wanted) => return,
        None => {}
        Some(tag) => {
            for record in merged(named) {
                let commit = record.commit.as_deref().unwrap_or_default();
                // Nothing has been read of this merge yet.
                let Some(holding) = repo.holding.get(commit) else {
                    return;
                };
                if !holding.iter().any(|t| t == tag) {
                    missing = Some(record.pull.number);
                    break;
                }
            }
            if merged(named).next().is_none() {
                let open =
                    |r: &&&Record| matches!(r.pull.state, PullState::Draft | PullState::Open);
                missing = named.iter().find(open).map(|r| r.pull.number);
            }
        }
    }
    let found = tag.filter(|_| missing.is_none());
    if let Some(tag) = found {
        step.link = release.map(derived::release_link).or_else(|| {
            Some(PlanLink {
                kind: PlanLinkKind::Tag,
                text: tag.to_string(),
                url: None,
            })
        });
        step.state = PlanState::Done;
        step.source = source;
        return;
    }
    // Still to come, also when it was said to be done.
    if step.state == PlanState::Done {
        step.state = PlanState::Todo;
        step.source = source;
    }
    if let (Some(number), Some(tag)) = (missing, tag) {
        let why = format!("{tag} exists but does not hold #{number}");
        step.note = Some(text::cut(&why, NOTE));
        step.source = source;
    }
}

/// Puts what is seen beside what `stated` says.
pub(super) fn observe(
    step: &mut PlanStep,
    stated: &StatedStep,
    said: Option<&PlanSaid>,
    agent: &Observed,
    records: &Records,
    named: &[&Record],
) {
    if stated.release.is_some() || stated.tag.is_some() {
        from_tags(step, stated, agent, named);
    } else if let Some(record) = stated.pull.as_ref().and_then(|p| records.named(p, agent)) {
        from_pull(step, agent, &record.pull);
    } else if !matches!(stated.state, PlanState::Todo | PlanState::Skipped) {
        // One still to come is not the earlier work of a subagent of that name.
        if let Some(worker) = stated.by.as_deref().and_then(|by| worker(by, agent)) {
            from_worker(step, worker);
        }
    }
    // Only the agent's word says so, and what the agent does says otherwise. One that waits
    // does not work, so only its end says that it no longer waits.
    let session = &agent.session;
    let ended = session.ended_at.is_some()
        || matches!(session.state, SessionState::Done | SessionState::Failed);
    step.stale = step.source == StepSource::Stated
        && match step.state {
            PlanState::Running => doing(session.state) != Doing::Works,
            PlanState::Waiting => ended,
            _ => false,
        };
    if step.stale || step.state != stated.state {
        step.said = said.cloned();
    }
}
