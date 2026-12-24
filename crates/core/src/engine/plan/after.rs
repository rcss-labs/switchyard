//! What became of an agent's work: its pull requests, kept by address so that they stay when the
//! agent goes on, the tags of its repository, read with git, and the releases that GitHub lists.
//! Only reads.

use super::derived::Observed;
use super::observed::{self, Records};
use super::*;
use crate::engine::sessions::github_repo;
use serde::{Deserialize, Serialize};
use switchyard_intake::pulls::{PullRef as Address, Seen};
use switchyard_proto::{MergeState, PullRequest, PullState};

/// Tags, releases and open pull requests are asked about this often while somebody looks.
const EVERY: chrono::TimeDelta = chrono::TimeDelta::seconds(60);
/// A pull request that could not be read is asked for again after this.
const AGAIN: chrono::TimeDelta = chrono::TimeDelta::minutes(5);
/// Nothing is asked about work that was finished longer ago than this.
const OVER: chrono::TimeDelta = chrono::TimeDelta::days(7);

/// What was observed of one pull request.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Record {
    pub pull: PullRequest,
    /// The commit its merge made.
    pub commit: Option<String>,
    pub merged_at: Option<DateTime<Utc>>,
    /// Since when it is ready to merge.
    pub ready_since: Option<DateTime<Utc>>,
}

impl Record {
    pub fn open(&self) -> bool {
        matches!(self.pull.state, PullState::Open | PullState::Draft)
    }

    /// Puts a read of the pull request into what is kept of it. True when something other than
    /// the time of the read is new.
    pub fn note(
        kept: &mut BTreeMap<String, Record>,
        pull: PullRequest,
        commit: Option<String>,
        now: DateTime<Utc>,
    ) -> bool {
        let before = kept.get(&pull.url);
        let merged = pull.state == PullState::Merged;
        let ready = pull.state == PullState::Open && pull.merge_state == Some(MergeState::Ready);
        let new = Record {
            commit: commit.or_else(|| before.and_then(|b| b.commit.clone())),
            merged_at: merged.then(|| before.and_then(|b| b.merged_at).unwrap_or(now)),
            ready_since: ready.then(|| before.and_then(|b| b.ready_since).unwrap_or(now)),
            pull,
        };
        let changed = before.is_none_or(|before| {
            let mut before = before.clone();
            before.pull.fetched_at = new.pull.fetched_at;
            before != new
        });
        kept.insert(new.pull.url.clone(), new);
        changed
    }
}

/// What was read of one repository. What was found stays.
#[derive(Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Repo {
    /// Its `owner/name` on GitHub.
    pub slug: Option<String>,
    /// By merge commit: the tags that hold it, the oldest first.
    pub holding: BTreeMap<String, Vec<String>>,
    /// The stated tags that were looked for, and those of them that there are.
    pub looked: BTreeSet<String>,
    pub present: BTreeSet<String>,
    /// Those of a holding tag or of a stated name.
    pub releases: Vec<Release>,
    pub problem: Option<String>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Release {
    pub tag: String,
    pub name: String,
    pub url: String,
}

impl Release {
    pub fn is(&self, wanted: &str) -> bool {
        self.tag == wanted || self.name == wanted
    }
}

/// The repository of an agent, on its computer.
pub(super) fn repo_key(session: &Session) -> Option<String> {
    let repo = session.repo_path.as_deref()?;
    Some(format!("{}\n{repo}", session.host))
}

/// Finished so long ago that nothing more is asked about its work.
fn long_over(session: &Session, now: DateTime<Utc>) -> bool {
    session.ended_at.is_some_and(|at| now - at > OVER)
}

/// What is still looked for in one repository.
#[derive(Default, Clone, PartialEq)]
pub(super) struct Wanted {
    /// By merge commit, the stated names that are measured against it.
    commits: BTreeMap<String, BTreeSet<String>>,
    /// Stated names that are measured against no merge.
    names: BTreeSet<String>,
}

impl Wanted {
    /// Without what has been found.
    fn open(mut self, repo: &Repo) -> Self {
        let released = |name: &str| repo.releases.iter().any(|r| r.is(name));
        self.commits.retain(|commit, names| {
            let holding = repo
                .holding
                .get(commit)
                .map(Vec::as_slice)
                .unwrap_or_default();
            let tagged = |name: &String| {
                holding.contains(name)
                    || repo
                        .releases
                        .iter()
                        .any(|r| r.is(name) && holding.contains(&r.tag))
            };
            !holding.iter().any(|t| released(t)) || !names.iter().all(tagged)
        });
        self.names
            .retain(|name| !repo.present.contains(name) && !released(name));
        self
    }

    fn is_empty(&self) -> bool {
        self.commits.is_empty() && self.names.is_empty()
    }
}

/// One repository to read, and the agent through whose computer it is read.
struct Round {
    key: String,
    session: Session,
    slug: Option<String>,
    wanted: Wanted,
}

/// What was last asked about a repository or a pull request, and when.
#[derive(Default)]
pub(super) struct Asked {
    repos: HashMap<String, (DateTime<Utc>, Wanted)>,
    pulls: HashMap<String, (DateTime<Utc>, bool)>,
}

/// A pull request to read, and the agent it is read for.
type Unread = (String, Address);

impl Engine {
    /// Reads what has become of the agents' work, as far as it is not known yet.
    pub(super) async fn plan_after(&self) {
        let now = self.now();
        let Ok(seen) = self.plan_composed() else {
            return;
        };
        for (_, address) in self.plan_unread(&seen, now) {
            self.plan_read_pull(address).await;
        }
        let Ok(seen) = self.plan_composed() else {
            return;
        };
        for round in self.plan_rounds(&seen, now) {
            self.plan_read_repo(round).await;
        }
    }

    /// The pull requests that the plan shows and nobody else reads: stated ones that are not the
    /// agent's present one, earlier ones that are still open, and one that was never seen.
    fn plan_unread(&self, seen: &[Observed], now: DateTime<Utc>) -> Vec<Unread> {
        let kept = self.plan.kept.lock().unwrap();
        let records = Records::new(&kept.pulls, &kept.repos, seen);
        let mut unread: Vec<Unread> = Vec::new();
        for agent in seen {
            let session = &agent.session;
            if long_over(session, now) {
                continue;
            }
            let present = session.pr_url.as_deref().and_then(Address::from_url);
            let is_present = |a: &Address| present.as_ref().is_some_and(|p| p.url() == a.url());
            let mut wanted: Vec<Address> = Vec::new();
            if agent.pull.is_none() {
                wanted.extend(present.clone());
            }
            let earlier = agent.earlier.iter().filter(|r| r.open());
            wanted.extend(earlier.filter_map(|r| Address::from_url(&r.pull.url)));
            let stated = kept.stated.get(&session.id);
            for pull in stated.iter().flat_map(|s| observed::stated_pulls(&s.plan)) {
                let address = match records.named(pull, agent) {
                    Some(record) if !record.open() => None,
                    Some(record) => Address::from_url(&record.pull.url),
                    None => records.address(pull, agent),
                };
                wanted.extend(address.filter(|a| !is_present(a)));
            }
            for address in wanted {
                if !unread.iter().any(|(_, a)| a.url() == address.url()) {
                    unread.push((session.id.clone(), address));
                }
            }
        }
        let mut asked = self.plan.asked.lock().unwrap();
        unread.retain(|(_, address)| {
            let url = address.url();
            let fresh = asked
                .pulls
                .get(&url)
                .is_some_and(|(at, failed)| now - *at < if *failed { AGAIN } else { EVERY });
            if !fresh {
                asked.pulls.insert(url, (now, false));
            }
            !fresh
        });
        unread
    }

    async fn plan_read_pull(&self, address: Address) {
        if self.pulls.limit().is_some() {
            return;
        }
        let Ok(github) = self.github_pulls().await else {
            return;
        };
        match github.read(&address, &mut Seen::default(), false).await {
            Ok(read) => {
                let now = self.now();
                let changed = {
                    let mut kept = self.plan.kept.lock().unwrap();
                    Record::note(&mut kept.pulls, read.pull, read.merge_commit, now)
                };
                if changed {
                    self.plan.touch();
                    self.plan_keep();
                }
            }
            Err(e) => {
                self.pulls.note_limit(&e);
                let mut asked = self.plan.asked.lock().unwrap();
                if let Some(last) = asked.pulls.get_mut(&address.url()) {
                    last.1 = true;
                }
            }
        }
    }

    /// One round for each repository where something is still looked for.
    fn plan_rounds(&self, seen: &[Observed], now: DateTime<Utc>) -> Vec<Round> {
        let kept = self.plan.kept.lock().unwrap();
        let records = Records::new(&kept.pulls, &kept.repos, seen);
        let mut rounds: BTreeMap<String, Round> = BTreeMap::new();
        for agent in seen {
            let session = &agent.session;
            let Some(key) = repo_key(session) else {
                continue;
            };
            if long_over(session, now) {
                continue;
            }
            let round = rounds.entry(key.clone()).or_insert_with(|| Round {
                key,
                session: session.clone(),
                slug: None,
                wanted: Wanted::default(),
            });
            round.slug = round.slug.take().or_else(|| records.slug(agent));
            let recent = |r: &&Record| r.merged_at.is_some_and(|at| now - at <= OVER);
            let own = agent.pull.iter().chain(&agent.earlier).filter(recent);
            for commit in own.filter_map(|r| r.commit.clone()) {
                round.wanted.commits.entry(commit).or_default();
            }
            let Some(stated) = kept.stated.get(&session.id) else {
                continue;
            };
            for group in &stated.plan.groups {
                let merged = observed::merged_in(group, agent, &records);
                let steps = group.goals.iter().flat_map(|g| &g.steps);
                for name in steps.flat_map(|s| [&s.tag, &s.release]).flatten() {
                    round.wanted.names.insert(name.clone());
                    for commit in merged
                        .iter()
                        .filter(|r| recent(r))
                        .filter_map(|r| r.commit.clone())
                    {
                        let names = round.wanted.commits.entry(commit).or_default();
                        names.insert(name.clone());
                    }
                }
            }
        }
        let mut asked = self.plan.asked.lock().unwrap();
        rounds
            .into_values()
            .filter_map(|mut round| {
                if let Some(repo) = kept.repos.get(&round.key) {
                    round.wanted = round.wanted.open(repo);
                }
                if round.wanted.is_empty() {
                    return None;
                }
                let fresh = asked
                    .repos
                    .get(&round.key)
                    .is_some_and(|(at, w)| now - *at < EVERY && *w == round.wanted);
                if fresh {
                    return None;
                }
                asked
                    .repos
                    .insert(round.key.clone(), (now, round.wanted.clone()));
                Some(round)
            })
            .collect()
    }

    async fn plan_read_repo(&self, round: Round) {
        let Round {
            key,
            session,
            slug,
            wanted,
        } = round;
        let Some(path) = session.repo_path.as_deref() else {
            return;
        };
        if session.host != LOCAL_HOST && self.host_needs_update(&session.host) {
            return;
        }
        let before = self.plan.kept.lock().unwrap().repos.get(&key).cloned();
        let mut repo = before.clone().unwrap_or_default();
        repo.problem = None;
        let ws = self.workspace(&session.host).map_err(|e| e.message);
        let mut asks: Vec<(Option<String>, Vec<String>)> = wanted
            .commits
            .iter()
            .map(|(commit, names)| (Some(commit.clone()), names.iter().cloned().collect()))
            .collect();
        if !wanted.names.is_empty() {
            asks.push((None, wanted.names.iter().cloned().collect()));
        }
        for (commit, names) in asks {
            let found = match &ws {
                Ok(ws) => ws
                    .tags_with(path, commit.clone(), names.clone())
                    .await
                    .map_err(|e| e.0),
                Err(why) => Err(why.clone()),
            };
            match found {
                Ok(found) => {
                    repo.looked.extend(names);
                    repo.present.extend(found.present);
                    if let Some(commit) = commit {
                        let holding = repo.holding.entry(commit).or_default();
                        add(holding, found.holding);
                    }
                }
                Err(why) => {
                    let what = format!(
                        "The tags of {} could not be read: {why}",
                        super::project(&session).1
                    );
                    repo.problem = Some(text::cut(&what, stated::NOTE));
                }
            }
        }
        if repo.slug.is_none() {
            repo.slug = slug;
        }
        if repo.slug.is_none() {
            if let Ok(ws) = &ws {
                let origin = ws.pushed_branch(&session.path).await.ok().flatten();
                repo.slug = origin.and_then(|(origin, _)| github_repo(&origin));
            }
        }
        if self.pulls.limit().is_none() {
            self.plan_read_releases(&mut repo, &wanted).await;
        }
        let changed = before.as_ref() != Some(&repo);
        self.plan.kept.lock().unwrap().repos.insert(key, repo);
        if changed {
            self.plan.touch();
            self.plan_keep();
        }
    }

    /// Without an answer of GitHub, what it said before stays.
    async fn plan_read_releases(&self, repo: &mut Repo, wanted: &Wanted) {
        let Some(slug) = repo.slug.clone() else {
            return;
        };
        let Ok(github) = self.github_pulls().await else {
            return;
        };
        if !wanted.commits.is_empty() {
            match github.tags(&slug).await {
                Ok(tags) => {
                    for (tag, sha) in tags {
                        if wanted.commits.contains_key(&sha) {
                            add(repo.holding.entry(sha).or_default(), vec![tag]);
                        }
                    }
                }
                Err(e) => self.pulls.note_limit(&e),
            }
        }
        match github.releases(&slug).await {
            Ok(releases) => {
                let holding: BTreeSet<&String> = repo.holding.values().flatten().collect();
                let named = |name: &String| {
                    holding.contains(name)
                        || wanted.names.contains(name)
                        || wanted.commits.values().any(|n| n.contains(name))
                };
                let new: Vec<Release> = releases
                    .into_iter()
                    .filter(|r| named(&r.tag) || named(&r.name))
                    .map(|r| Release {
                        tag: text::cut(&r.tag, stated::TITLE),
                        name: text::cut(&r.name, stated::TITLE),
                        url: r.url,
                    })
                    .collect();
                for release in new {
                    if !repo.releases.iter().any(|r| r.tag == release.tag) {
                        repo.releases.push(release);
                    }
                }
            }
            Err(e) => self.pulls.note_limit(&e),
        }
    }
}

fn add(to: &mut Vec<String>, tags: Vec<String>) {
    for tag in tags {
        if !to.contains(&tag) {
            to.push(tag);
        }
    }
}
