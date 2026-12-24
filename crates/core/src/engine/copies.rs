//! The worktrees and scratch folders Switchyard made: what is in them, how big they are, and
//! removing the ones that hold nothing of their own (docs/api.md, "Copies"). Nothing here runs
//! by itself: the owner opens the card and presses Free.

use super::*;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use switchyard_proto::{
    Copies, CopiesState, CopyKind, FreeJob, FreeResult, FreeState, MergedState, PullState, Reason,
    ReasonKind, RemovedCopy, TerminalStatus, WorkCopy,
};
use switchyard_proto::{WorkspaceKind, LOCAL_HOST};
use switchyard_workspace::copies::{reason_words, CopyAgent, CopyAsk};
use switchyard_workspace::expand_tilde;

/// How long a removed copy is offered to be brought back.
const BACK_DAYS: i64 = 7;
/// A size is measured again after this long, when an agent did something since.
const OLD_SIZE_HOURS: i64 = 24;
/// A copy that was over its time gets ten times as long after this.
const CUT_AGAIN_MINUTES: i64 = 10;
/// At most one `copies_changed` in this time.
const TELL_EVERY: Duration = Duration::from_secs(1);
/// Between two looks for what became of a removal.
const LOOK_AGAIN: Duration = Duration::from_secs(1);
const NOT_KNOWN: &str = "not known yet: the computer did not answer; it is looked at again";
/// How many copies are looked at together.
const AT_ONCE: usize = 8;
const MOST_IDS: usize = 1000;
const MOST_NAMES: usize = 100;

#[derive(Clone, Serialize, Deserialize)]
struct Size {
    bytes: u64,
    at_least: bool,
    measured_at: DateTime<Utc>,
}

#[derive(Clone, Serialize, Deserialize)]
struct Gone {
    copy: RemovedCopy,
    ask: CopyAsk,
    /// The removal was asked for and what came of it is not written down yet.
    #[serde(default)]
    pending: bool,
    /// The agents whose copy it is.
    #[serde(default)]
    owners: Vec<String>,
}

/// The head of the merged pull request of an agent's branch: after a restart GitHub has not been
/// asked yet.
#[derive(Clone, Serialize, Deserialize)]
struct Merged {
    branch: String,
    head: String,
}

/// `copies.json`. A file of its own, so that an older version still opens the database.
#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    sizes: BTreeMap<String, Size>,
    removed: Vec<Gone>,
    /// By session: when its copy was removed.
    agents: BTreeMap<String, DateTime<Utc>>,
    build_names: BTreeMap<String, Vec<String>>,
    merged: BTreeMap<String, Merged>,
}

/// A folder that may be a copy.
#[derive(Clone)]
struct Candidate {
    host: String,
    path: String,
    kind: CopyKind,
    /// As the owner and `projects.list` know it; empty for a scratch folder.
    project: String,
    repo: String,
    root: String,
    base: Option<String>,
    branch: Option<String>,
}

/// Why a copy was not freed; `settle` is a removal whose outcome is still to be found.
struct Stayed {
    reason: String,
    settle: Option<(Gone, Vec<String>)>,
    not_known: bool,
}

impl From<String> for Stayed {
    fn from(reason: String) -> Self {
        Stayed {
            reason,
            settle: None,
            not_known: false,
        }
    }
}

impl From<&str> for Stayed {
    fn from(reason: &str) -> Self {
        reason.to_string().into()
    }
}

struct Found {
    candidate: Candidate,
    copy: WorkCopy,
    ask: CopyAsk,
    head: Option<String>,
    /// The agents whose copy it is.
    owners: Vec<Session>,
    /// Every agent that has this folder or one below it.
    users: Vec<String>,
}

#[derive(Default)]
pub(super) struct OldCopies {
    file: PathBuf,
    kept: Mutex<Kept>,
    /// What the last look found.
    seen: Mutex<(Vec<Arc<Found>>, Vec<String>)>,
    job: Mutex<Option<FreeJob>>,
    stop: AtomicBool,
    measuring: AtomicBool,
    looking: tokio::sync::Mutex<()>,
    told: Mutex<Option<Instant>>,
    /// Set when `copies.json` could not be read.
    lost: Option<String>,
}

impl OldCopies {
    pub(super) fn load(data_dir: &Path) -> Self {
        let file = data_dir.join("copies.json");
        let there = file.exists();
        let kept = super::own_file::read(&file);
        let lost = (there && !file.exists()).then(|| {
            "What was removed before could not be read; it is kept in copies.json.broken."
                .to_string()
        });
        let copies = Self {
            file,
            kept: Mutex::new(kept),
            lost,
            ..Self::default()
        };
        if copies.lost.is_some() {
            copies.keep(|_| {});
        }
        copies
    }

    fn keep<T>(&self, change: impl FnOnce(&mut Kept) -> T) -> T {
        let mut kept = self.kept.lock().unwrap();
        let result = change(&mut kept);
        let text = serde_json::to_vec(&*kept).unwrap_or_default();
        let written = super::own_file::write(&self.file, &text);
        if let Err(e) = written {
            tracing::warn!("cannot write copies.json: {e}");
        }
        result
    }

    fn running(&self) -> bool {
        let job = self.job.lock().unwrap();
        job.as_ref().is_some_and(|j| j.current.is_some())
    }

    /// When the copy of this agent was removed and not brought back.
    pub(super) fn removed_at(&self, session: &str) -> Option<DateTime<Utc>> {
        self.kept.lock().unwrap().agents.get(session).copied()
    }
}

fn id_of(host: &str, path: &str) -> String {
    let text = format!("{host}\0{path}");
    let digest = ring::digest::digest(&ring::digest::SHA256, text.as_bytes());
    digest.as_ref()[..16]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Where the worktrees of a repository are made.
pub(super) fn worktree_root(configured: Option<&str>, repo: &str, home: &str) -> String {
    match configured.filter(|r| !r.is_empty()) {
        Some(root) => expand_tilde(root, Path::new(home))
            .to_string_lossy()
            .into_owned(),
        None => {
            let name = Path::new(repo)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            format!("{home}/switchyard/worktrees/{name}")
        }
    }
}

/// The root a session's copy stands in: the configured one, or where it is, when the setting
/// changed since the copy was made.
fn root_of(configured: String, path: &str) -> String {
    let path = Path::new(path);
    let real = std::fs::canonicalize(&configured).unwrap_or_else(|_| PathBuf::from(&configured));
    match path.starts_with(&configured) || path.starts_with(&real) {
        true => configured,
        false => path
            .parent()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or(configured),
    }
}

fn agent_reason() -> Reason {
    Reason {
        kind: ReasonKind::Agent,
        count: None,
        names: Vec::new(),
    }
}

/// Why a copy that is not removable stays.
fn why(copy: &WorkCopy) -> String {
    if !copy.only_here.is_empty() {
        let words: Vec<String> = copy.only_here.iter().map(reason_words).collect();
        return words.join(", ");
    }
    match copy.merged {
        MergedState::Merged | MergedState::Empty => "its agent has not finished".into(),
        _ => "not known to be merged".into(),
    }
}

impl Engine {
    pub(super) fn copy_build_names(&self, project: &str) -> Vec<String> {
        let kept = self.copies.kept.lock().unwrap();
        kept.build_names.get(project).cloned().unwrap_or_default()
    }

    /// May the program of this agent be at work?
    fn at_work(&self, session: &Session) -> bool {
        matches!(
            session.state,
            SessionState::Preparing | SessionState::Running
        ) || matches!(
            session.terminal,
            TerminalStatus::Live | TerminalStatus::Elsewhere
        ) || self.run_may_remain(&session.id) == Some(true)
            || self.old_agent_remains(session).is_some()
    }

    /// Remembers the merged pull requests that are followed, and says which there are.
    fn merged_requests(&self, sessions: &[Session]) -> BTreeMap<String, Merged> {
        let found: Vec<(String, Merged)> = sessions
            .iter()
            .filter_map(|s| {
                let pull = self.pull_known(&s.id)?;
                let same = s.branch.as_deref() == Some(pull.branch.as_str());
                (pull.state == PullState::Merged && same).then(|| {
                    let merged = Merged {
                        branch: pull.branch,
                        head: pull.head_sha,
                    };
                    (s.id.clone(), merged)
                })
            })
            .collect();
        self.copies.keep(|kept| {
            kept.merged.extend(found);
            kept.merged.clone()
        })
    }

    /// Every folder that may be a copy, and the hosts that could not be asked.
    async fn candidates(&self, sessions: &[Session]) -> (Vec<Candidate>, Vec<String>) {
        let configured = self.store.list_repos().unwrap_or_default();
        let mut hosts: BTreeSet<&str> = sessions.iter().map(|s| s.host.as_str()).collect();
        hosts.insert(LOCAL_HOST);
        let (mut found, mut not_listed) = (BTreeMap::new(), Vec::new());
        for host in hosts {
            let home = match (self.host_connected(host), self.workspace(host)) {
                (true, Ok(ws)) => ws.home().await.ok().map(|home| (ws, home)),
                _ => None,
            };
            let Some((ws, home)) = home else {
                let what = match self.host_needs_update(host) {
                    true => "update Switchyard there",
                    false => "not connected",
                };
                not_listed.push(format!("{host}: {what}"));
                continue;
            };
            let full = |path: &str| {
                expand_tilde(path, Path::new(&home))
                    .to_string_lossy()
                    .into_owned()
            };
            let scratch = full(&self.settings().scratch_root);
            let root_for = |repo: &str| {
                let config = configured.iter().find(|r| r.path == repo);
                worktree_root(config.map(|r| r.worktree_root.as_str()), repo, &home)
            };
            let mut repos: BTreeSet<&str> = BTreeSet::new();
            if host == LOCAL_HOST {
                repos.extend(configured.iter().map(|r| r.path.as_str()));
            }
            // The newest last, so that its branch and base are the ones taken.
            let mut here: Vec<&Session> = sessions.iter().filter(|s| s.host == host).collect();
            here.sort_by_key(|s| s.created_at);
            for s in here {
                repos.extend(s.repo_path.as_deref());
                let own = !s.path.is_empty() && s.graduated_to.is_none();
                let project = s.repo_path.clone().unwrap_or_default();
                let candidate = match s.workspace_kind {
                    WorkspaceKind::Worktree if own && !project.is_empty() => Candidate {
                        host: host.to_string(),
                        path: s.path.clone(),
                        kind: CopyKind::Worktree,
                        repo: full(&project),
                        root: root_of(root_for(&project), &s.path),
                        project,
                        base: s.base_branch.clone(),
                        branch: s.branch.clone(),
                    },
                    WorkspaceKind::Scratch if own => Candidate {
                        host: host.to_string(),
                        path: s.path.clone(),
                        kind: CopyKind::Scratch,
                        repo: s.path.clone(),
                        root: root_of(scratch.clone(), &s.path),
                        project: String::new(),
                        base: None,
                        branch: None,
                    },
                    _ => continue,
                };
                found.insert((host.to_string(), s.path.clone()), candidate);
            }
            for repo in repos {
                let root = root_for(repo);
                let listed = ws.copies_under(&full(repo), &root).await;
                let Ok(listed) = listed else {
                    not_listed.push(format!("{host}: update Switchyard there"));
                    break;
                };
                for path in listed {
                    found
                        .entry((host.to_string(), path.clone()))
                        .or_insert_with(|| Candidate {
                            host: host.to_string(),
                            path,
                            kind: CopyKind::Worktree,
                            project: repo.to_string(),
                            repo: full(repo),
                            root: root.clone(),
                            base: configured
                                .iter()
                                .find(|r| r.path == repo)
                                .map(|r| r.default_base_branch.clone()),
                            branch: None,
                        });
                }
            }
        }
        (found.into_values().collect(), not_listed)
    }

    /// Looks into one folder. `Ok(None)`: it is not a copy. `Err`: its host did not answer.
    async fn inspect(
        &self,
        candidate: Candidate,
        sessions: &[Session],
        merged: &BTreeMap<String, Merged>,
        scan: Option<String>,
    ) -> Result<Option<Found>, String> {
        let agents = sessions
            .iter()
            .filter(|s| s.host == candidate.host && !s.path.is_empty())
            .map(|s| CopyAgent {
                id: s.id.clone(),
                path: s.path.clone(),
                live: !super::is_over(s.state) || self.at_work(s),
            })
            .collect();
        // Which pull request is asked about does not depend on where a folder agent stands.
        let mut owners: Vec<Session> = sessions
            .iter()
            .filter(|s| {
                s.host == candidate.host
                    && s.path == candidate.path
                    && s.workspace_kind != WorkspaceKind::Folder
                    && s.graduated_to.is_none()
            })
            .cloned()
            .collect();
        owners.sort_by_key(|s| s.created_at);
        let request = owners.iter().rev().find_map(|s| {
            let found = merged.get(&s.id)?;
            (s.branch.as_deref() == Some(found.branch.as_str())).then(|| found.head.clone())
        });
        let ask = CopyAsk {
            kind: candidate.kind,
            repo: candidate.repo.clone(),
            path: candidate.path.clone(),
            root: candidate.root.clone(),
            base: candidate.base.clone(),
            pr_head: request,
            build_names: self.copy_build_names(&candidate.project),
            agents,
            scan,
        };
        let ws = self.workspace(&candidate.host).map_err(|e| e.message)?;
        let Some(facts) = ws.copy_facts(ask.clone()).await.map_err(|e| e.0)? else {
            return Ok(None);
        };
        let users: Vec<&Session> = sessions
            .iter()
            .filter(|s| facts.inside.iter().any(|i| i.id == s.id))
            .collect();
        let mut only_here = facts.only_here.clone();
        let at_work = users.iter().any(|s| self.at_work(s));
        if at_work && !only_here.iter().any(|r| r.kind == ReasonKind::Agent) {
            only_here.insert(0, agent_reason());
        }
        // An agent that is not over keeps its copy, unless the pull request of that copy is
        // merged and no program of it runs.
        let waiting: Vec<&&Session> = users.iter().filter(|s| !super::is_over(s.state)).collect();
        let finishable =
            ask.pr_head.is_some() && waiting.iter().all(|s| owners.iter().any(|o| o.id == s.id));
        let done = matches!(facts.merged, MergedState::Merged | MergedState::Empty);
        let removable = done && only_here.is_empty() && (waiting.is_empty() || finishable);
        let owner = owners.last();
        let copy = WorkCopy {
            id: id_of(&candidate.host, &candidate.path),
            host: candidate.host.clone(),
            project: candidate.project.clone(),
            path: candidate.path.clone(),
            branch: facts.branch.clone().or_else(|| candidate.branch.clone()),
            kind: candidate.kind,
            session_id: owner.map(|s| s.id.clone()),
            session_name: owner.map(|s| s.name.clone()),
            bytes: None,
            at_least: false,
            measured_at: None,
            merged: facts.merged,
            merged_at: facts.merged_at,
            only_here,
            removable,
            finishes_agent: removable && !waiting.is_empty(),
        };
        Ok(Some(Found {
            users: users.iter().map(|s| s.id.clone()).collect(),
            candidate,
            copy,
            ask,
            head: facts.head,
            owners,
        }))
    }

    /// Looks at everything again.
    async fn look_at_copies(&self) {
        let _one = self.copies.looking.lock().await;
        let sessions = self.store.list_sessions().unwrap_or_default();
        let merged = self.merged_requests(&sessions);
        let (candidates, mut not_listed) = self.candidates(&sessions).await;
        // The computers look at their processes once for the whole list.
        let scan = uuid::Uuid::new_v4().to_string();
        let mut found = Vec::new();
        for batch in candidates.chunks(AT_ONCE) {
            let mut looks = tokio::task::JoinSet::new();
            for candidate in batch.iter().cloned() {
                let (engine, sessions, merged) = (self.arc(), sessions.clone(), merged.clone());
                let scan = Some(scan.clone());
                looks.spawn(async move {
                    let host = candidate.host.clone();
                    let look = engine.inspect(candidate, &sessions, &merged, scan).await;
                    look.map_err(|e| (host, e))
                });
            }
            while let Some(look) = looks.join_next().await {
                match look {
                    Ok(Ok(Some(one))) => found.push(Arc::new(one)),
                    Ok(Err((host, e))) => {
                        let what = match e.contains("older than") {
                            true => "update Switchyard there",
                            false => "not connected",
                        };
                        not_listed.push(format!("{host}: {what}"));
                    }
                    _ => {}
                }
            }
        }
        found.sort_by(|a, b| (&a.copy.host, &a.copy.path).cmp(&(&b.copy.host, &b.copy.path)));
        not_listed.extend(self.copies.lost.clone());
        not_listed.sort();
        not_listed.dedup();
        let now = self.now();
        let ids: BTreeSet<&str> = found.iter().map(|f| f.copy.id.as_str()).collect();
        self.copies.keep(|kept| {
            // One that stands there again was brought back, or never went.
            kept.removed.retain(|gone| {
                gone.pending
                    || !ids.contains(gone.copy.id.as_str())
                        && now - gone.copy.removed_at < chrono::Duration::days(BACK_DAYS)
            });
            // A host that was not asked keeps what was measured there.
            if not_listed.is_empty() {
                kept.sizes.retain(|id, _| ids.contains(id.as_str()));
            }
        });
        *self.copies.seen.lock().unwrap() = (found, not_listed);
    }

    /// The list as it is known now.
    fn copies_view(&self) -> Copies {
        let (found, not_listed) = self.copies.seen.lock().unwrap().clone();
        let kept = self.copies.kept.lock().unwrap();
        let copies: Vec<WorkCopy> = found
            .iter()
            .map(|f| {
                let mut copy = f.copy.clone();
                if let Some(size) = kept.sizes.get(&copy.id) {
                    copy.bytes = Some(size.bytes);
                    copy.at_least = size.at_least;
                    copy.measured_at = Some(size.measured_at);
                }
                copy
            })
            .collect();
        let bytes = |all: &mut dyn Iterator<Item = &WorkCopy>| all.filter_map(|c| c.bytes).sum();
        let removable = || copies.iter().filter(|c| c.removable);
        Copies {
            state: match self.copies.measuring.load(Ordering::SeqCst) {
                true => CopiesState::Measuring,
                false => CopiesState::Ready,
            },
            count: copies.len() as u32,
            bytes: bytes(&mut copies.iter()),
            removable_count: removable().count() as u32,
            removable_bytes: bytes(&mut removable()),
            removed: kept
                .removed
                .iter()
                .filter(|g| g.ask.kind == CopyKind::Worktree)
                .map(|g| RemovedCopy {
                    not_known: g.pending,
                    ..g.copy.clone()
                })
                .collect(),
            job: self.copies.job.lock().unwrap().clone(),
            not_listed,
            build_names: Some(kept.build_names.clone()),
            copies: Some(copies),
        }
    }

    /// `copies_changed`, at most once a second; the last one of a piece of work waits its turn.
    async fn tell_copies(&self, with_list: bool, last: bool) {
        let wait = {
            let told = self.copies.told.lock().unwrap();
            told.and_then(|at| TELL_EVERY.checked_sub(at.elapsed()))
        };
        match wait {
            Some(wait) if last => tokio::time::sleep(wait).await,
            Some(_) => return,
            None => {}
        }
        *self.copies.told.lock().unwrap() = Some(Instant::now());
        let mut view = self.copies_view();
        if !with_list {
            view.copies = None;
            view.build_names = None;
        }
        self.bus.publish(&Event::CopiesChanged(Box::new(view)));
    }

    /// Measures the sizes that are due, one folder after another.
    fn start_measuring(&self, all: bool) {
        let now = self.now();
        let (found, _) = self.copies.seen.lock().unwrap().clone();
        let limit = self.cfg.copy_measure_limit;
        let due: Vec<(Arc<Found>, Duration)> = {
            let kept = self.copies.kept.lock().unwrap();
            found
                .into_iter()
                .filter_map(|f| {
                    let Some(size) = kept.sizes.get(&f.copy.id) else {
                        return Some((f, limit));
                    };
                    let age = now - size.measured_at;
                    if size.at_least && age > chrono::Duration::minutes(CUT_AGAIN_MINUTES) {
                        return Some((f, limit * 10));
                    }
                    let worked = f
                        .owners
                        .iter()
                        .any(|s| s.last_event_at.is_some_and(|at| at > size.measured_at));
                    let old = age > chrono::Duration::hours(OLD_SIZE_HOURS);
                    (all || old && worked).then_some((f, limit))
                })
                .collect()
        };
        if due.is_empty() || self.copies.measuring.swap(true, Ordering::SeqCst) {
            return;
        }
        let engine = self.arc();
        tokio::spawn(async move {
            for (found, limit) in due {
                let Ok(ws) = engine.workspace(&found.copy.host) else {
                    continue;
                };
                if let Ok(Some(size)) = ws.copy_size(&found.copy.path, limit).await {
                    let size = Size {
                        bytes: size.bytes,
                        at_least: !size.complete,
                        measured_at: engine.now(),
                    };
                    let id = found.copy.id.clone();
                    engine.copies.keep(|kept| kept.sizes.insert(id, size));
                    engine.tell_copies(true, false).await;
                }
            }
            engine.copies.measuring.store(false, Ordering::SeqCst);
            engine.tell_copies(true, true).await;
        });
    }

    pub(super) async fn copies_list(&self, measure: bool) -> ApiResult {
        // A job changes what there is; until it ends the list is the one it works from.
        if !self.copies.running() {
            self.look_at_copies().await;
            self.start_measuring(measure);
        }
        to_value(&self.copies_view())
    }

    pub(super) async fn copies_free(&self, ids: Vec<String>) -> ApiResult {
        if ids.len() > MOST_IDS {
            return Err(invalid("at most 1000 copies at once"));
        }
        let known = |id: &String| {
            let seen = self.copies.seen.lock().unwrap();
            seen.0.iter().any(|f| &f.copy.id == id)
        };
        if !ids.iter().all(known) && !self.copies.running() {
            self.look_at_copies().await;
        }
        if !ids.iter().all(known) {
            return Err(not_found("that copy"));
        }
        {
            let mut job = self.copies.job.lock().unwrap();
            if job.as_ref().is_some_and(|j| j.current.is_some()) {
                return Err(conflict("copies are being freed already"));
            }
            self.copies.stop.store(false, Ordering::SeqCst);
            *job = Some(FreeJob {
                total: ids.len() as u32,
                current: ids.first().cloned(),
                ..FreeJob::default()
            });
        }
        let started = self.copies_view();
        if !ids.is_empty() {
            let engine = self.arc();
            tokio::spawn(async move { engine.free(ids).await });
        }
        to_value(&started)
    }

    fn with_job(&self, change: impl FnOnce(&mut FreeJob)) {
        if let Some(job) = self.copies.job.lock().unwrap().as_mut() {
            change(job);
        }
    }

    async fn free(&self, ids: Vec<String>) {
        for id in ids {
            if self.copies.stop.load(Ordering::SeqCst) {
                break;
            }
            self.with_job(|job| job.current = Some(id.clone()));
            self.tell_copies(false, false).await;
            let (outcome, settle) = match self.free_one(&id).await {
                Ok(bytes) => (Ok(bytes), None),
                Err(stayed) => {
                    let state = match stayed.not_known {
                        true => FreeState::NotKnown,
                        false => FreeState::Kept,
                    };
                    (Err((state, stayed.reason)), stayed.settle)
                }
            };
            self.with_job(|job| {
                job.done += 1;
                job.freed_bytes += outcome.as_ref().copied().unwrap_or(0);
                job.results.push(FreeResult {
                    id,
                    state: match &outcome {
                        Ok(_) => FreeState::Removed,
                        Err((state, _)) => *state,
                    },
                    removed: outcome.is_ok(),
                    reason: outcome.err().map(|(_, reason)| reason),
                });
            });
            // After the result is there, so that what is found out can be written into it.
            if let Some((gone, held)) = settle {
                self.settle(gone, held);
            }
        }
        let now = self.now();
        self.with_job(|job| {
            job.current = None;
            job.finished_at = Some(now);
        });
        self.tell_copies(true, true).await;
    }

    /// Removes one copy if it still may go, and says how much that freed.
    async fn free_one(&self, id: &str) -> Result<u64, Stayed> {
        let listed = {
            let seen = self.copies.seen.lock().unwrap();
            seen.0.iter().find(|f| f.copy.id == id).cloned()
        };
        let listed = listed.ok_or("it is not there any more")?;
        if self.removal_of(id).is_some_and(|g| g.pending) {
            return Err(Stayed {
                not_known: true,
                ..NOT_KNOWN.into()
            });
        }
        // Nothing brings these agents back while their folder goes.
        let mut busy: Vec<_> = listed
            .users
            .iter()
            .map(|id| self.mark_busy(id))
            .collect::<Result<_, _>>()
            .map_err(|_| "an agent is working here".to_string())?;
        let sessions = self.store.list_sessions().map_err(|e| e.to_string())?;
        let merged = self.merged_requests(&sessions);
        let now = self
            .inspect(listed.candidate.clone(), &sessions, &merged, None)
            .await?
            .ok_or("it is not a copy of Switchyard's any more")?;
        if !now.copy.removable {
            return Err(why(&now.copy).into());
        }
        for user in now.users.iter().filter(|u| !listed.users.contains(u)) {
            busy.push(
                self.mark_busy(user)
                    .map_err(|_| "an agent is working here")?,
            );
        }
        let bytes = {
            let kept = self.copies.kept.lock().unwrap();
            kept.sizes.get(id).map(|s| s.bytes)
        };
        let ws = self
            .workspace(&now.copy.host)
            .map_err(|e| e.message.clone())?;
        // Written before: a Core that stops in the middle finishes this at its next start.
        let gone = Gone {
            copy: RemovedCopy {
                id: id.to_string(),
                host: now.copy.host.clone(),
                project: now.copy.project.clone(),
                path: now.copy.path.clone(),
                branch: now.copy.branch.clone(),
                head: now.head.clone().unwrap_or_default(),
                bytes,
                removed_at: self.now(),
                session_id: now.copy.session_id.clone(),
                not_known: false,
            },
            ask: now.ask.clone(),
            pending: true,
            owners: now.owners.iter().map(|s| s.id.clone()).collect(),
        };
        self.copies.keep(|kept| {
            kept.removed.retain(|g| g.copy.id != id);
            kept.removed.push(gone.clone());
        });
        match ws.remove_copy(now.ask.clone()).await {
            Ok(Ok(_)) => self.removed(&gone),
            Ok(Err(kept)) => {
                self.not_removed(id);
                return Err(kept.into());
            }
            // It may still be going on: the agents stay held until that is known.
            Err(_) => {
                for held in busy {
                    std::mem::forget(held);
                }
                return Err(Stayed {
                    settle: Some((gone, now.users.clone())),
                    not_known: true,
                    ..NOT_KNOWN.into()
                });
            }
        }
        Ok(bytes.unwrap_or(0))
    }

    fn removal_of(&self, id: &str) -> Option<Gone> {
        let kept = self.copies.kept.lock().unwrap();
        kept.removed.iter().find(|g| g.copy.id == id).cloned()
    }

    fn not_removed(&self, id: &str) {
        self.copies
            .keep(|kept| kept.removed.retain(|g| g.copy.id != id));
    }

    /// Writes down that a copy is gone. Done again after a stop in the middle, it changes
    /// nothing twice.
    fn removed(&self, gone: &Gone) {
        let id = &gone.copy.id;
        let at = gone.copy.removed_at;
        self.copies.keep(|kept| {
            kept.sizes.remove(id);
            for owner in &gone.owners {
                kept.agents.insert(owner.clone(), at);
            }
        });
        self.copies
            .seen
            .lock()
            .unwrap()
            .0
            .retain(|f| &f.copy.id != id);
        for owner in &gone.owners {
            let mut finishes = false;
            let updated = self.update_session(owner, |s| {
                finishes = !super::is_over(s.state);
                if finishes {
                    s.state = match s.pr_url {
                        Some(_) => SessionState::Review,
                        None => SessionState::Done,
                    };
                    s.waiting_reason = None;
                    s.interruption = None;
                    s.pinned = false;
                    s.ended_at = Some(at);
                }
                true
            });
            if finishes && updated.is_ok() {
                self.forget_run(owner);
            }
        }
        self.copies.keep(|kept| {
            for g in kept.removed.iter_mut().filter(|g| &g.copy.id == id) {
                g.pending = false;
            }
        });
    }

    /// Asks until it is known what became of a removal, then writes it down and lets the
    /// agents go. `held` are marked busy.
    fn settle(&self, gone: Gone, held: Vec<String>) {
        let engine = self.arc();
        tokio::spawn(async move {
            let mut stop = engine.stop.subscribe();
            loop {
                let there = match engine.workspace(&gone.copy.host) {
                    Ok(ws) => ws.copy_there(&gone.copy.path).await.ok(),
                    Err(_) => None,
                };
                match there {
                    Some(true) => {
                        engine.not_removed(&gone.copy.id);
                        engine.found_out(&gone, false);
                    }
                    Some(false) => {
                        engine.removed(&gone);
                        engine.found_out(&gone, true);
                    }
                    None => {
                        tokio::select! {
                            _ = tokio::time::sleep(LOOK_AGAIN) => continue,
                            _ = stop.changed() => return,
                        }
                    }
                }
                break;
            }
            for id in &held {
                engine.resuming.lock().unwrap().remove(id);
            }
            engine.tell_copies(true, true).await;
        });
    }

    /// The result of the job that did not know now says what happened.
    fn found_out(&self, gone: &Gone, removed: bool) {
        self.with_job(|job| {
            let unknown = job
                .results
                .iter_mut()
                .find(|r| r.id == gone.copy.id && r.state == FreeState::NotKnown);
            if let Some(result) = unknown {
                result.removed = removed;
                result.state = match removed {
                    true => FreeState::Removed,
                    false => FreeState::Kept,
                };
                result.reason = (!removed).then(|| "it was not removed".to_string());
                if removed {
                    job.freed_bytes += gone.copy.bytes.unwrap_or(0);
                }
            }
        });
    }

    /// The removals that an earlier run of Core did not see the end of.
    pub(super) fn settle_removals(&self) {
        let pending: Vec<Gone> = {
            let kept = self.copies.kept.lock().unwrap();
            kept.removed.iter().filter(|g| g.pending).cloned().collect()
        };
        for gone in pending {
            let held: Vec<String> = gone
                .owners
                .iter()
                .filter(|id| self.resuming.lock().unwrap().insert((*id).clone()))
                .cloned()
                .collect();
            self.settle(gone, held);
        }
    }

    pub(super) fn copies_stop(&self) -> ApiResult {
        if self.copies.running() {
            self.copies.stop.store(true, Ordering::SeqCst);
            self.with_job(|job| job.stopping = true);
        }
        to_value(&self.copies_view())
    }

    pub(super) async fn copies_restore(&self, id: &str) -> ApiResult {
        if self.copies.running() {
            return Err(conflict("copies are being freed"));
        }
        let gone = {
            let kept = self.copies.kept.lock().unwrap();
            let offered = |g: &&Gone| g.copy.id == id && g.ask.kind == CopyKind::Worktree;
            kept.removed.iter().find(offered).cloned()
        };
        let gone = gone.ok_or_else(|| not_found("that removed copy"))?;
        if gone.pending {
            return Err(conflict(NOT_KNOWN));
        }
        let ws = self.workspace(&gone.copy.host)?;
        ws.restore_copy(gone.ask, gone.copy.branch, gone.copy.head)
            .await
            .map_err(|e| internal(e.0))?
            .map_err(conflict)?;
        let sessions = self.store.list_sessions().map_err(store_err)?;
        let back: Vec<&Session> = sessions
            .iter()
            .filter(|s| s.host == gone.copy.host && s.path == gone.copy.path)
            .collect();
        self.copies.keep(|kept| {
            kept.removed.retain(|g| g.copy.id != id);
            for s in &back {
                kept.agents.remove(&s.id);
            }
        });
        for s in back {
            let _ = self.update_session(&s.id, |_| true);
        }
        self.copies_list(false).await
    }

    pub(super) async fn copies_build_names(
        &self,
        project: String,
        names: Vec<String>,
    ) -> ApiResult {
        let fine = |n: &String| !n.is_empty() && !n.contains('/') && n.len() <= 200;
        if project.is_empty() || names.len() > MOST_NAMES || !names.iter().all(fine) {
            return Err(invalid(
                "a build name is one folder or file name, without `/`; at most 100 of them",
            ));
        }
        self.copies.keep(|kept| {
            match names.is_empty() {
                true => kept.build_names.remove(&project),
                false => kept.build_names.insert(project.clone(), names),
            };
        });
        self.copies_list(false).await
    }
}
