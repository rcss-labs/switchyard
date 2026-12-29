//! The plan screen (docs/api.md, "Plan"): what the agents stated and what Core sees of them, put
//! together. It shows and nothing more: nothing here holds back or checks what an agent does.

mod after;
mod changes;
mod derived;
mod observed;
mod owner;
mod stated;
mod text;
mod told;

pub(super) use changes::plan_loop;
pub(super) use told::{plan_text, quoted};

use super::*;
use chrono::{DateTime, Utc};
use derived::{Observed, Tied};
use observed::Records;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use switchyard_proto::{
    Event, Plan, PlanChange, PlanCounts, PlanGoal, PlanGroup, PlanSaid, PlanSource, PlanState,
    PlanStep, PlanWait, PlanWaitKind, StatedPlan, StepSource, TerminalStatus, Worker, WorkerState,
    LOCAL_HOST,
};

/// What is seen of the agents, and whether something new of it is kept.
type Observing = (Vec<Observed>, bool);

/// Drops what no agent's work and no stated step speaks of any more.
fn forget(
    pulls: &mut BTreeMap<String, after::Record>,
    repos: &mut BTreeMap<String, after::Repo>,
    had: &BTreeMap<String, Vec<String>>,
    stated: &BTreeMap<String, Stated>,
    seen: &[Observed],
) {
    let had: HashSet<&String> = had.values().flatten().collect();
    let named: Vec<_> = stated
        .values()
        .flat_map(|s| observed::stated_pulls(&s.plan))
        .collect();
    pulls.retain(|url, record| {
        had.contains(url)
            || named.iter().any(|pull| match pull {
                switchyard_proto::PullRef::Number(n) => *n == record.pull.number,
                switchyard_proto::PullRef::Url(u) => {
                    u.trim_end_matches('/').eq_ignore_ascii_case(url)
                }
            })
    });
    let folders: HashSet<String> = seen
        .iter()
        .filter_map(|a| after::repo_key(&a.session))
        .collect();
    repos.retain(|key, _| folders.contains(key));
}

/// The step that the ended subagents fold into.
const ENDED: &str = "w:ended";
/// A goal that is all done folds to one line after this.
const FOLDS_AFTER: chrono::TimeDelta = chrono::TimeDelta::days(1);
const MARKS: usize = 10_000;

#[derive(Default)]
pub(super) struct Planner {
    /// One refresh at a time: it reads the sessions and then compares with what was before.
    refreshing: Mutex<()>,
    kept: Mutex<Kept>,
    /// Something that the plan shows has changed.
    touched: AtomicBool,
    unwritten: AtomicBool,
    writing: AtomicBool,
    /// Held while the files are written; true when Core has written them for the last time.
    disk: Mutex<bool>,
    /// What was last read of who works inside each agent.
    workers: Mutex<HashMap<String, Vec<Worker>>>,
    reading: AtomicBool,
    /// When tags, releases and pull requests were last asked about.
    asked: Mutex<after::Asked>,
    told: Mutex<changes::Told>,
    /// That what was kept could not be read; said until the owner has looked.
    broken: Mutex<Option<String>>,
}

/// `plan.json`.
#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    /// By session.
    stated: BTreeMap<String, Stated>,
    /// By address: what was observed of each pull request.
    pulls: BTreeMap<String, after::Record>,
    /// By session: the addresses of the pull requests it had, in that order.
    had: BTreeMap<String, Vec<String>>,
    /// By session: those inside it that have ended, which a new start of Core has not read yet.
    workers: BTreeMap<String, Vec<Worker>>,
    /// By computer and folder: the tags and releases that were found.
    repos: BTreeMap<String, after::Repo>,
    /// The state each step was last seen in, and since when.
    marks: BTreeMap<String, Mark>,
    /// The goals that were seen: a step that is new in one of them is news.
    goals: BTreeSet<String>,
    /// The plan was put together once: nothing is news before that.
    composed: bool,
    seen_at: Option<DateTime<Utc>>,
    owner: owner::Owner,
    /// In a file of its own.
    #[serde(skip)]
    log: VecDeque<PlanChange>,
}

#[derive(Clone, Serialize, Deserialize)]
struct Stated {
    plan: StatedPlan,
    at: DateTime<Utc>,
    /// What the agent says of each step, and since when it says it.
    said: BTreeMap<String, PlanSaid>,
}

#[derive(Clone, Copy, Serialize, Deserialize)]
struct Mark {
    state: PlanState,
    since: DateTime<Utc>,
}

impl Planner {
    pub(super) fn load(data_dir: &std::path::Path) -> Self {
        let file = data_dir.join("plan.json");
        let there = file.exists();
        let mut kept: Kept = super::own_file::read(&file);
        // One that could not be read has been moved aside.
        let broken = (there && !file.exists()).then(|| {
            "The plan kept before could not be read. It is set aside beside plan.json.".into()
        });
        kept.log = changes::read(data_dir);
        Self {
            broken: Mutex::new(broken),
            kept: Mutex::new(kept),
            touched: AtomicBool::new(true),
            ..Self::default()
        }
    }

    /// Something that the plan shows has changed; it is looked at with the next turn.
    pub(super) fn touch(&self) {
        self.touched.store(true, Ordering::SeqCst);
    }
}

/// What a step is known by over time. A stated step keeps its history when it moves in the plan.
fn key(goal: &str, step: &PlanStep) -> String {
    match &step.session_id {
        // By its agent and its own id, wherever the owner has put it.
        Some(session) => {
            let id = step.id.strip_prefix(session.as_str());
            let id = id.and_then(|rest| rest.strip_prefix(':'));
            format!("{session}\n{}", id.unwrap_or(&step.id))
        }
        None => format!("{goal}\n{}", step.id),
    }
}

fn counts(groups: &[PlanGroup]) -> PlanCounts {
    let mut counts = PlanCounts::default();
    let goals = groups.iter().flat_map(|g| &g.goals).filter(|g| !g.hidden);
    for step in goals.flat_map(|g| &g.steps) {
        *match step.state {
            _ if step.stale => &mut counts.stale,
            PlanState::Todo => &mut counts.todo,
            PlanState::Running => &mut counts.running,
            PlanState::Waiting => &mut counts.waiting,
            PlanState::Done => &mut counts.done,
            PlanState::Failed => &mut counts.failed,
            PlanState::Skipped => &mut counts.skipped,
        } += 1;
    }
    counts
}

fn goal(id: String, title: String, source: PlanSource, session: &str) -> PlanGoal {
    PlanGoal {
        id,
        title,
        source,
        session_ids: vec![session.to_string()],
        done: 0,
        total: 0,
        steps: Vec::new(),
        stated_at: None,
        hidden: false,
        folded: false,
    }
}

fn step(id: String, title: String, state: PlanState, source: StepSource) -> PlanStep {
    PlanStep {
        id,
        title,
        state,
        source,
        session_id: None,
        worker: None,
        by: None,
        since: None,
        waiting_for: None,
        note: None,
        said: None,
        stale: false,
        link: None,
    }
}

/// The project of an agent, as a group: its key and its name.
fn project(session: &Session) -> (String, String) {
    let folder = match (&session.repo_path, session.workspace_kind) {
        (Some(repo), _) => repo.as_str(),
        (None, switchyard_proto::WorkspaceKind::Scratch) => "Scratch",
        (None, _) => session.path.as_str(),
    };
    let name = folder.trim_end_matches('/').rsplit('/').next();
    let name = name.filter(|n| !n.is_empty()).unwrap_or(folder);
    (
        format!("p:{}:{folder}", session.host),
        text::cut(name, stated::TITLE),
    )
}

/// One goal for each agent that stated nothing, by project.
fn derived_groups<'a>(seen: impl Iterator<Item = &'a Observed>) -> Vec<PlanGroup> {
    let mut groups: Vec<PlanGroup> = Vec::new();
    for seen in seen {
        let session = &seen.session;
        let (key, name) = project(session);
        let title = text::cut(&session.name, stated::TITLE);
        let id = format!("a:{}", session.id);
        let mut goal = goal(id, title, PlanSource::Project, &session.id);
        goal.steps = derived::steps(seen);
        match groups.iter_mut().find(|g| g.id == key) {
            Some(group) => group.goals.push(goal),
            None => groups.push(PlanGroup {
                id: key,
                title: name,
                source: PlanSource::Project,
                goals: vec![goal],
            }),
        }
    }
    groups
}

/// What waits for the owner.
fn waits(seen: &[Observed], groups: &[PlanGroup], now: DateTime<Utc>) -> Vec<PlanWait> {
    let mut waits = Vec::new();
    let wait = |kind, session: &Session, title: &str, since| PlanWait {
        kind,
        session_id: session.id.clone(),
        title: title.to_string(),
        text: None,
        since,
        question_id: None,
        url: None,
        goal: None,
        step: None,
    };
    for agent in seen {
        let session = &agent.session;
        if let Some(question) = &session.question {
            let mut asked = wait(
                PlanWaitKind::Question,
                session,
                &text::cut(&session.name, stated::TITLE),
                question.asked_at,
            );
            asked.text = Some(text::cut(&question.title, stated::NOTE));
            asked.question_id = Some(question.id.clone());
            waits.push(asked);
        }
    }
    let by_id: HashMap<&str, &Observed> = seen.iter().map(|a| (a.session.id.as_str(), a)).collect();
    for goal in groups.iter().flat_map(|g| &g.goals).filter(|g| !g.hidden) {
        for step in goal.steps.iter().filter(|s| s.state == PlanState::Waiting) {
            let agent = step.session_id.as_deref().and_then(|id| by_id.get(id));
            let Some(agent) = agent else { continue };
            let since = step.since.unwrap_or(now);
            let for_you = step.waiting_for.as_deref() == Some("you");
            if step.source == StepSource::Stated && for_you {
                let mut stated = wait(PlanWaitKind::Step, &agent.session, &step.title, since);
                stated.text = step.note.clone();
                stated.goal = Some(goal.id.clone());
                stated.step = Some(step.id.clone());
                waits.push(stated);
            }
        }
        // A pull request that is ready to merge.
        for id in &goal.session_ids {
            let Some(agent) = by_id.get(id.as_str()) else {
                continue;
            };
            let Some(pull) = &agent.pull else { continue };
            let ready = pull.ready_since;
            let pull = &pull.pull;
            let told = waits
                .iter()
                .any(|w| w.url.as_deref() == Some(pull.url.as_str()));
            if let Some(since) = ready.filter(|_| !told) {
                let title = text::cut(&pull.title, stated::TITLE);
                let mut merge = wait(PlanWaitKind::Pull, &agent.session, &title, since);
                merge.text = Some("Ready to merge".into());
                merge.url = Some(pull.url.clone());
                waits.push(merge);
            }
        }
    }
    waits.sort_by_key(|w| w.since);
    waits
}

/// The groups that one agent stated, and in the one of its present work what Core sees of the
/// agent beside them.
fn stated_groups(agent: &Observed, stated: &Stated, records: &Records) -> Vec<PlanGroup> {
    let session = &agent.session;
    let id = &session.id;
    let mut tied = Tied::default();
    for given in stated.plan.groups.iter().flat_map(|g| &g.goals) {
        for step in &given.steps {
            let named = step.pull.as_ref().and_then(|p| records.named(p, agent));
            tied.pulls.extend(named.map(|r| r.pull.url.clone()));
            tied.tags.extend(step.tag.clone());
            tied.releases.extend(step.release.clone());
        }
    }
    let mut groups: Vec<PlanGroup> = stated
        .plan
        .groups
        .iter()
        .map(|group| (group, observed::named_in(group, agent, records)))
        .map(|(group, named)| PlanGroup {
            id: format!("g:{id}:{}", group.id),
            title: match group.title.as_str() {
                "" => text::cut(&session.name, stated::TITLE),
                title => title.to_string(),
            },
            source: PlanSource::Stated,
            goals: group
                .goals
                .iter()
                .map(|g| {
                    let key = format!("s:{id}:{}", g.id);
                    let mut goal = goal(key, g.title.clone(), PlanSource::Stated, id);
                    goal.stated_at = Some(stated.at);
                    goal.steps = g
                        .steps
                        .iter()
                        .map(|s| {
                            let title = s.title.clone();
                            let source = StepSource::Stated;
                            let mut step = step(s.id.clone(), title, s.state, source);
                            step.session_id = Some(id.clone());
                            step.by = s.by.clone();
                            step.waiting_for = s.waiting_for.clone();
                            step.note = s.note.clone();
                            let said = stated.said.get(&s.id);
                            observed::observe(&mut step, s, said, agent, records, &named);
                            tied.workers.extend(step.worker.clone());
                            step
                        })
                        .collect();
                    goal
                })
                .collect(),
        })
        .collect();
    let steps = derived::untied(agent, &tied);
    let at_work = |g: &PlanGroup| {
        let over = |s: &PlanStep| matches!(s.state, PlanState::Done | PlanState::Skipped);
        g.goals.iter().flat_map(|g| &g.steps).any(|s| !over(s))
    };
    let present = groups.iter().position(at_work);
    let present = present.or(groups.len().checked_sub(1));
    if let Some(group) = present.filter(|_| !steps.is_empty()) {
        let title = "Seen by Switchyard".into();
        let mut goal = goal(format!("a:{id}"), title, PlanSource::Project, id);
        goal.steps = steps;
        groups[group].goals.push(goal);
    }
    groups
}

/// A step that was stated again under another id, with the same title in the same goal and the
/// same state, is the same step: what is kept of it moves to the new id.
fn renamed(
    session: &str,
    before: &mut Stated,
    plan: &StatedPlan,
    marks: &mut BTreeMap<String, Mark>,
) {
    let goals = |plan: &StatedPlan| -> Vec<switchyard_proto::StatedGoal> {
        plan.groups.iter().flat_map(|g| g.goals.clone()).collect()
    };
    let (old, new) = (goals(&before.plan), goals(plan));
    let ids = |goals: &[switchyard_proto::StatedGoal]| -> HashSet<String> {
        let steps = goals.iter().flat_map(|g| &g.steps);
        steps.map(|s| s.id.clone()).collect()
    };
    let (were, are) = (ids(&old), ids(&new));
    let mut taken = HashSet::new();
    for goal in &new {
        let earlier = old.iter().find(|g| g.id == goal.id);
        let earlier = earlier.or_else(|| old.iter().find(|g| g.title == goal.title));
        let Some(earlier) = earlier else { continue };
        for step in goal.steps.iter().filter(|s| !were.contains(&s.id)) {
            let same = earlier.steps.iter().find(|was| {
                !are.contains(&was.id)
                    && !taken.contains(&was.id)
                    && (&was.title, was.state) == (&step.title, step.state)
            });
            let Some(was) = same else { continue };
            taken.insert(was.id.clone());
            if let Some(said) = before.said.remove(&was.id) {
                before.said.insert(step.id.clone(), said);
            }
            if let Some(mark) = marks.remove(&format!("{session}\n{}", was.id)) {
                marks.insert(format!("{session}\n{}", step.id), mark);
            }
        }
    }
}

fn refused(path: String, reason: String) -> RpcError {
    RpcError {
        code: switchyard_proto::error_code::INVALID_PARAMS,
        message: match path.as_str() {
            "" => format!("the plan does not fit: {reason}"),
            path => format!("the plan does not fit at {path}: {reason}"),
        },
        data: Some(json!({"path": path, "reason": reason})),
    }
}

impl Engine {
    fn plan_file(&self) -> PathBuf {
        self.cfg.data_dir.join("plan.json")
    }

    /// The tags and releases that hold a merged pull request of the agent, into the timeline.
    fn timeline_holds(&self, agent: &Observed, now: DateTime<Utc>) {
        let merged = agent.pull.iter().chain(&agent.earlier).filter(|record| {
            record.pull.state == switchyard_proto::PullState::Merged
                && record
                    .merged_at
                    .is_some_and(|at| self.timeline.keeps(at, now))
        });
        for record in merged {
            let commit = record.commit.as_deref().unwrap_or_default();
            let Some(tags) = agent.repo.holding.get(commit) else {
                continue;
            };
            let (id, pull) = (&agent.session.id, &record.pull);
            for tag in tags {
                self.timeline.holds(id, "tag", tag, pull, now);
                if agent.repo.releases.iter().any(|r| r.tag == *tag) {
                    self.timeline.holds(id, "release", tag, pull, now);
                }
            }
        }
    }

    /// What is known of every agent, the oldest first, with what is kept of its work.
    fn plan_observed(&self, kept: &mut Kept, now: DateTime<Utc>) -> Result<Observing, RpcError> {
        let mut sessions = self.store.list_sessions().map_err(store_err)?;
        sessions.sort_by(|a, b| (a.created_at, &a.id).cmp(&(b.created_at, &b.id)));
        let mut new = false;
        let seen = sessions
            .into_iter()
            .map(|session| {
                let session = self.shown(session);
                let progress = self.progress_known(&session.id);
                let present = session
                    .pr_url
                    .as_deref()
                    .and_then(switchyard_intake::pulls::PullRef::from_url)
                    .map(|p| p.url());
                if let Some((pull, commit)) = self.pull_read(&session.id) {
                    if Some(&pull.url) == present.as_ref() {
                        new |= after::Record::note(&mut kept.pulls, pull, commit, now);
                    }
                }
                let had = kept.had.entry(session.id.clone()).or_default();
                if let Some(url) = present.as_ref().filter(|u| kept.pulls.contains_key(*u)) {
                    if !had.contains(url) {
                        had.push(url.clone());
                        new = true;
                    }
                }
                let repo = after::repo_key(&session).and_then(|key| kept.repos.get(&key));
                let home = repo.and_then(|r| r.slug.clone()).or_else(|| {
                    let first = had.first().or(present.as_ref())?;
                    Some(kept.pulls.get(first)?.pull.repo.clone())
                });
                let record = |url: &String| kept.pulls.get(url).cloned();
                let read = self.plan.workers.lock().unwrap().get(&session.id).cloned();
                if let Some(read) = &read {
                    let over =
                        |w: &&Worker| matches!(w.state, WorkerState::Done | WorkerState::Failed);
                    let over: Vec<Worker> = read.iter().filter(over).cloned().collect();
                    if kept
                        .workers
                        .get(&session.id)
                        .map_or(!over.is_empty(), |k| *k != over)
                    {
                        kept.workers.insert(session.id.clone(), over);
                        new = true;
                    }
                }
                let observed = Observed {
                    lists: progress.lists,
                    activity: progress.activity,
                    workers: read
                        .or_else(|| kept.workers.get(&session.id).cloned())
                        .unwrap_or_default(),
                    pull: present.as_ref().and_then(record),
                    earlier: had
                        .iter()
                        .filter(|url| Some(*url) != present.as_ref())
                        .filter_map(record)
                        .collect(),
                    repo: repo.cloned().unwrap_or_default(),
                    home,
                    session,
                };
                self.timeline_holds(&observed, now);
                observed
            })
            .collect();
        Ok((seen, new))
    }

    /// That GitHub limits requests, and until when, to the whole minute.
    fn plan_limited(&self, now: DateTime<Utc>) -> Option<String> {
        let left = chrono::TimeDelta::from_std(self.pulls.limit_left()?).ok()?;
        let until = now + left + chrono::TimeDelta::milliseconds(59_999);
        let until = until.with_timezone(&chrono::Local).format("%H:%M");
        Some(format!(
            "GitHub limits requests until {until}; what the plan shows of it may be old."
        ))
    }

    /// The agents as the plan sees them now.
    fn plan_composed(&self) -> Result<Vec<Observed>, RpcError> {
        let now = self.now();
        let mut kept = self.plan.kept.lock().unwrap();
        Ok(self.plan_observed(&mut kept, now)?.0)
    }

    /// The plan as it stands, compared with how it stood.
    fn plan_refresh(&self) -> Result<Plan, RpcError> {
        let _one = self.plan.refreshing.lock().unwrap();
        let now = self.now();
        let mut kept = self.plan.kept.lock().unwrap();
        let (seen, new) = self.plan_observed(&mut kept, now)?;
        let records = Records::new(&kept.pulls, &kept.repos, &seen);
        let mut groups: Vec<PlanGroup> = seen
            .iter()
            .filter_map(|a| Some(stated_groups(a, kept.stated.get(&a.session.id)?, &records)))
            .flatten()
            .collect();
        groups.extend(derived_groups(
            seen.iter()
                .filter(|a| !kept.stated.contains_key(&a.session.id)),
        ));

        let Kept {
            stated,
            had,
            pulls,
            repos,
            workers,
            marks,
            goals,
            composed,
            log,
            owner,
            ..
        } = &mut *kept;
        let there: HashSet<&str> = seen.iter().map(|a| a.session.id.as_str()).collect();
        let held = (stated.len(), had.len(), owner.clone());
        stated.retain(|session, _| there.contains(session.as_str()));
        had.retain(|session, urls| there.contains(session.as_str()) && !urls.is_empty());
        workers.retain(|session, _| there.contains(session.as_str()));
        forget(pulls, repos, had, stated, &seen);
        let mut groups = owner.arrange(groups, &there, marks, now);
        let mut moved = new || !*composed || held != (stated.len(), had.len(), owner.clone());
        let mut present = HashSet::new();
        for group in &mut groups {
            for goal in &mut group.goals {
                let known = !goals.insert(goal.id.clone());
                moved |= !known;
                for step in &mut goal.steps {
                    // One word for the owner, which is what the apps look for.
                    if step.waiting_for.as_deref().is_some_and(told::means_owner) {
                        step.waiting_for = Some("you".into());
                    }
                    let key = key(&goal.id, step);
                    let since = match marks.get(&key) {
                        Some(mark) if mark.state == step.state => mark.since,
                        before => {
                            let from = before.map(|mark| mark.state);
                            let news = from.is_some() || changes::news(step.state, known);
                            // When a step entered as running, for the timeline: no news.
                            let entered = before.is_none() && step.state == PlanState::Running;
                            if *composed && news || entered {
                                let change = PlanChange {
                                    at: step.since.filter(|_| entered).unwrap_or(now),
                                    group: group.id.clone(),
                                    goal: goal.id.clone(),
                                    step: step.id.clone(),
                                    title: step.title.clone(),
                                    from,
                                    to: step.state,
                                };
                                changes::keep(log, change);
                            }
                            // A subagent tells when it began and ended.
                            let since = step.since.unwrap_or(now);
                            let state = step.state;
                            marks.insert(key.clone(), Mark { state, since });
                            moved = true;
                            since
                        }
                    };
                    step.since = Some(since);
                    present.insert(key);
                }
                let done = goal.steps.iter().filter(|s| s.state == PlanState::Done);
                goal.done = done.count() as u32;
                goal.total = goal.steps.len() as u32;
                goal.folded = goal.total > 0
                    && goal.done == goal.total
                    && goal
                        .steps
                        .iter()
                        .all(|s| s.since.is_some_and(|at| now - at >= FOLDS_AFTER));
            }
        }
        *composed = true;
        // What is not seen for a moment keeps its mark while its agent is there: a pull request
        // that is read again after a restart has not just been merged.
        let there = |key: &str| {
            let agent = key.split('\n').next().unwrap_or_default();
            seen.iter().any(|a| agent.contains(&a.session.id))
        };
        let before = (marks.len(), goals.len());
        marks.retain(|key, _| present.contains(key) || there(key));
        goals.retain(|id| there(id) || groups.iter().flat_map(|g| &g.goals).any(|g| g.id == *id));
        // An agent that runs for weeks leaves many steps behind.
        if marks.len() > MARKS {
            marks.retain(|key, _| present.contains(key));
        }
        moved |= (marks.len(), goals.len()) != before;
        let seen_at = kept.seen_at;
        let changes = changes::since(&kept.log, seen_at, now, |change| {
            let goals = groups.iter().flat_map(|g| &g.goals);
            let mut goals = goals.filter(|g| g.id == change.goal);
            goals.any(|g| g.steps.iter().any(|s| s.id == change.step))
        });
        let mut notes: Vec<String> = seen.iter().filter_map(|a| a.repo.problem.clone()).collect();
        notes.sort();
        notes.dedup();
        notes.extend(self.plan.broken.lock().unwrap().clone());
        notes.extend(self.plan_limited(now));
        drop(kept);
        if moved {
            self.plan_keep();
        }
        let plan = Plan {
            counts: counts(&groups),
            waits: waits(&seen, &groups, now),
            groups,
            notes,
            seen_at,
            changes,
            taught_text: String::new(),
        };
        self.plan_tell(&plan);
        Ok(plan)
    }

    /// Reads who works inside the agents and what became of their work, off the path of the
    /// caller: only while somebody looks.
    fn plan_look(&self) {
        if self.plan.reading.swap(true, Ordering::SeqCst) {
            return;
        }
        let engine = self.arc();
        tokio::spawn(async move {
            engine.plan_workers().await;
            engine.plan_after().await;
            engine.plan.reading.store(false, Ordering::SeqCst);
        });
    }

    async fn plan_workers(&self) {
        let Ok(sessions) = self.store.list_sessions() else {
            return;
        };
        for session in sessions {
            let live = matches!(
                session.terminal,
                TerminalStatus::Live | TerminalStatus::Elsewhere
            );
            let known = self.plan.workers.lock().unwrap().contains_key(&session.id);
            // One that ended is read once.
            if (!live && known) || session.path.is_empty() {
                continue;
            }
            if session.host != LOCAL_HOST && self.host_needs_update(&session.host) {
                continue;
            }
            let Ok(ws) = self.workspace(&session.host) else {
                continue;
            };
            let ask = self.workers_ask(&session);
            let since = ask.since;
            let Ok(mut found) = ws.workers(ask).await else {
                continue;
            };
            // Those that ended before this run began are of the last one.
            found.workers.retain(|w| match (since, w.ended_at) {
                (Some(since), Some(ended)) => ended >= since,
                _ => true,
            });
            self.plan_saw_workers(&session.id, found.workers);
        }
    }

    pub(super) fn plan_saw_workers(&self, session: &str, workers: Vec<Worker>) {
        let mut all = self.plan.workers.lock().unwrap();
        if all.get(session) != Some(&workers) {
            all.insert(session.to_string(), workers);
            self.plan.touch();
        }
    }

    pub(super) fn plan_get(&self, p: switchyard_proto::PlanGet) -> ApiResult {
        if p.look != Some(false) {
            self.plan_look();
        }
        self.plan_answer()
    }

    /// The plan as an app gets it: with the text that an agent of this computer is told. What is
    /// compared for `plan_changed` is without it.
    fn plan_answer(&self) -> ApiResult {
        let mut plan = self.plan_refresh()?;
        plan.taught_text = self.local_taught_text();
        to_value(&plan)
    }

    pub(super) fn plan_report(&self, p: switchyard_proto::PlanReport) -> ApiResult {
        self.session(&p.session_id)?;
        let plan = stated::read(&p.plan).map_err(|(path, reason)| refused(path, reason))?;
        let now = self.now();
        let steps: Vec<_> = plan
            .groups
            .iter()
            .flat_map(|g| &g.goals)
            .flat_map(|g| &g.steps)
            .collect();
        let count = steps.len() as u32;
        {
            let mut kept = self.plan.kept.lock().unwrap();
            // A plan without steps is no plan: it takes the earlier one back.
            let mut before = kept.stated.remove(&p.session_id);
            if let Some(before) = &mut before {
                renamed(&p.session_id, before, &plan, &mut kept.marks);
            }
            let said = steps
                .iter()
                .map(|step| {
                    let was = before.as_ref().and_then(|b| b.said.get(&step.id));
                    let said = was.filter(|w| w.state == step.state).cloned();
                    let said = said.unwrap_or(PlanSaid {
                        state: step.state,
                        at: now,
                    });
                    (step.id.clone(), said)
                })
                .collect();
            let stated = Stated {
                plan,
                at: now,
                said,
            };
            if count > 0 {
                kept.stated.insert(p.session_id, stated);
            }
        }
        self.plan_keep();
        self.plan_refresh()?;
        to_value(&switchyard_proto::PlanReported { steps: count })
    }

    pub(super) fn plan_step(&self, p: switchyard_proto::PlanStepSet) -> ApiResult {
        self.session(&p.session_id)?;
        let optional = |value: &Option<String>, path: &str, most| match value {
            Some(given) if !text::plain(given).is_empty() => {
                stated::said(&Value::from(given.as_str()), path, most).map(Some)
            }
            _ => Ok(None),
        };
        let note = optional(&p.note, "note", stated::NOTE);
        let note = note.map_err(|(path, reason)| refused(path, reason))?;
        let waiting_for = optional(&p.waiting_for, "waiting_for", stated::TITLE);
        let waiting_for = waiting_for.map_err(|(path, reason)| refused(path, reason))?;
        let now = self.now();
        {
            let mut kept = self.plan.kept.lock().unwrap();
            let stated = kept.stated.get_mut(&p.session_id);
            let stated = stated.ok_or_else(|| not_found("step"))?;
            let goals = stated.plan.groups.iter_mut().flat_map(|g| &mut g.goals);
            let step = goals.flat_map(|g| &mut g.steps).find(|s| s.id == p.id);
            let step = step.ok_or_else(|| not_found("step"))?;
            if step.state != p.state {
                let said = PlanSaid {
                    state: p.state,
                    at: now,
                };
                stated.said.insert(p.id.clone(), said);
                step.state = p.state;
                step.waiting_for = None;
            }
            step.note = note.or(step.note.take());
            if p.state == PlanState::Waiting {
                step.waiting_for = waiting_for.or(step.waiting_for.take());
            }
            stated.at = now;
        }
        self.plan_keep();
        self.plan_refresh()?;
        empty()
    }

    /// For the timeline: what changed in the plan, oldest first, and the steps that run now, by
    /// session and step id.
    pub(super) fn plan_history(&self) -> (Vec<PlanChange>, HashSet<(String, String)>) {
        let kept = self.plan.kept.lock().unwrap();
        let running = kept
            .marks
            .iter()
            .filter(|(_, mark)| mark.state == PlanState::Running)
            .filter_map(|(key, _)| key.split_once('\n'))
            .map(|(session, step)| (session.to_string(), step.to_string()))
            .collect();
        (kept.log.iter().cloned().collect(), running)
    }

    /// What Core holds of one agent's plan, for `yard plan show`.
    pub(super) fn plan_show(&self, session: &str) -> ApiResult {
        self.session(session)?;
        let kept = self.plan.kept.lock().unwrap();
        let plan = kept.stated.get(session).map(|s| &s.plan);
        Ok(json!({ "plan": plan }))
    }

    /// Writes `plan.json` off the path of the caller.
    fn plan_keep(&self) {
        self.plan.unwritten.store(true, Ordering::SeqCst);
        if self.plan.writing.swap(true, Ordering::SeqCst) {
            return;
        }
        let engine = self.arc();
        tokio::task::spawn_blocking(move || loop {
            let written = engine.plan_write();
            engine.plan.writing.store(false, Ordering::SeqCst);
            // What changed while it was written. A write that failed waits for the next turn.
            if !written
                || !engine.plan.unwritten.load(Ordering::SeqCst)
                || engine.plan.writing.swap(true, Ordering::SeqCst)
            {
                return;
            }
        });
    }

    /// False when it could not be written; then it is still to write.
    fn plan_write(&self) -> bool {
        let ended = self.plan.disk.lock().unwrap();
        // The files may be another Core's by now.
        if !self.plan.unwritten.swap(false, Ordering::SeqCst) || *ended {
            return true;
        }
        let kept = self.plan.kept.lock().unwrap().clone();
        let log = self.cfg.data_dir.join(changes::FILE);
        let written = changes::written(&kept.log)
            .and_then(|text| super::own_file::write(&log, &text))
            .and_then(|()| serde_json::to_vec(&kept).map_err(std::io::Error::from))
            .and_then(|text| super::own_file::write(&self.plan_file(), &text));
        if let Err(e) = &written {
            tracing::warn!("the plan is not kept: {e}");
            self.plan.unwritten.store(true, Ordering::SeqCst);
        }
        written.is_ok()
    }

    /// Writes what an earlier try could not.
    fn plan_keep_again(&self) {
        if self.plan.unwritten.load(Ordering::SeqCst) {
            self.plan_keep();
        }
    }

    /// Everything that is not written yet, before Core ends. Nothing is written after it, also not
    /// by a look at the plan that is still under way.
    pub(super) fn plan_flush(&self) {
        self.plan_write();
        *self.plan.disk.lock().unwrap() = true;
    }
}
