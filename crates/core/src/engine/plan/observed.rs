//! What is observed wins over what is said: a stated step that names a pull request or a subagent
//! takes its state from there, and the agent's word stays beside it where the two differ.

use super::after::{self, Record, Repo};
use super::derived::{doing, pull_link, Doing, Observed};
use super::{derived, text};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use switchyard_intake::pulls::PullRef as Address;
use switchyard_proto::{
    MergeState, PlanLink, PlanLinkKind, PlanSaid, PlanState, PlanStep, PullRef, PullRequest,
    PullState, SessionState, StatedPlan, StatedStep, StepSource, Worker, WorkerKind, WorkerState,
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

/// What a stated tag or release is measured against.
#[derive(Clone, Copy)]
pub(super) enum Against<'a> {
    /// The agent has no pull request: that it is there is enough.
    Anywhere,
    /// The merge of its own pull request.
    Merge(&'a Record),
    /// Its pull request is not merged, or not opened yet.
    NotMerged,
    /// Its pull request is named and Core does not see it.
    Unknown,
}

pub(super) fn stated_pulls(plan: &StatedPlan) -> impl Iterator<Item = &PullRef> {
    let goals = plan.groups.iter().flat_map(|g| &g.goals);
    goals.flat_map(|g| &g.steps).filter_map(|s| s.pull.as_ref())
}

/// What each goal that names a tag or a release is measured against, by goal id: the pull
/// request that a step of the goal names, else the agent's own ones in the order of the goals.
pub(super) fn measures<'a>(
    plan: &'a StatedPlan,
    agent: &'a Observed,
    records: &'a Records<'a>,
) -> HashMap<&'a str, Against<'a>> {
    let merged = |record: &'a Record| match record.pull.state {
        PullState::Merged if record.commit.is_some() => Against::Merge(record),
        PullState::Merged => Against::Unknown,
        _ => Against::NotMerged,
    };
    let claimed: HashSet<&str> = stated_pulls(plan)
        .filter_map(|p| records.named(p, agent))
        .map(|r| r.pull.url.as_str())
        .collect();
    let mut free = agent
        .earlier
        .iter()
        .chain(&agent.pull)
        .filter(|r| !claimed.contains(r.pull.url.as_str()));
    let none = agent.pull.is_none() && agent.earlier.is_empty();
    let mut measures = HashMap::new();
    for goal in plan.groups.iter().flat_map(|g| &g.goals) {
        let tagged = |s: &StatedStep| s.tag.is_some() || s.release.is_some();
        if !goal.steps.iter().any(tagged) {
            continue;
        }
        let against = match goal.steps.iter().find_map(|s| s.pull.as_ref()) {
            Some(pull) => records.named(pull, agent).map_or(Against::Unknown, merged),
            None if none => Against::Anywhere,
            None => free.next().map_or(Against::NotMerged, merged),
        };
        measures.insert(goal.id.as_str(), against);
    }
    measures
}

/// Every stated tag and release name, with what it is measured against.
pub(super) fn stated_names<'a>(
    plan: &'a StatedPlan,
    agent: &'a Observed,
    records: &'a Records<'a>,
) -> Vec<(&'a str, Against<'a>)> {
    let measures = measures(plan, agent, records);
    let goals = plan.groups.iter().flat_map(|g| &g.goals);
    goals
        .filter_map(|g| Some((g, *measures.get(g.id.as_str())?)))
        .flat_map(|(goal, against)| {
            let names = goal.steps.iter().flat_map(|s| [&s.tag, &s.release]);
            names.flatten().map(move |name| (name.as_str(), against))
        })
        .collect()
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

/// A step that names a release or a tag.
fn from_tags(step: &mut PlanStep, stated: &StatedStep, agent: &Observed, against: Against) {
    let repo = &agent.repo;
    let wanted = stated.release.as_ref().or(stated.tag.as_ref());
    let wanted = wanted.map(String::as_str).unwrap_or_default();
    let holding = match against {
        Against::Unknown => return,
        Against::NotMerged => Some(&[][..]),
        // Nothing has been read of this merge yet.
        Against::Merge(record) => {
            let commit = record.commit.as_deref().unwrap_or_default();
            let Some(holding) = repo.holding.get(commit) else {
                return;
            };
            Some(holding.as_slice())
        }
        Against::Anywhere if !repo.looked.contains(wanted) => return,
        Against::Anywhere => None,
    };
    let holds = |tag: &str| holding.is_none_or(|h| h.iter().any(|t| t == tag));
    let (found, source) = if stated.release.is_some() {
        let release = repo.releases.iter().find(|r| r.is(wanted) && holds(&r.tag));
        step.link = release.map(derived::release_link);
        (release.is_some(), StepSource::Release)
    } else {
        let found = holds(wanted) && (holding.is_some() || repo.present.contains(wanted));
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
    records: &Records,
    against: Option<Against>,
) {
    if stated.release.is_some() || stated.tag.is_some() {
        from_tags(step, stated, agent, against.unwrap_or(Against::Unknown));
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
