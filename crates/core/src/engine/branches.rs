//! The branches of all agents (`branches.*`). Read while somebody asks, never by itself; only
//! `branches.fetch` asks a remote.

use super::*;
use std::collections::{BTreeMap, HashSet};
use std::time::{Duration, Instant};
use switchyard_proto::{
    BranchPull, BranchRow, Branches, BranchesFetch, LastCommit, PullState, RepoBranches,
    WorkspaceKind, LOCAL_HOST,
};
use switchyard_workspace::branch_facts::BranchFacts;

/// A client that shows the screen asks every 30 seconds.
const FRESH: Duration = Duration::from_secs(25);
/// For one folder.
const LIMIT: Duration = Duration::from_secs(5);
/// For all of them; what is not read by then is not known.
const ALL_LIMIT: Duration = Duration::from_secs(9);
const AT_ONCE: usize = 16;

/// `(host, repository)`; `""` holds the scratch folders.
type Key = (String, String);

#[derive(Default)]
pub(crate) struct BranchesState {
    kept: Mutex<Kept>,
    /// Held while reading, so that calls that come together wait for one read.
    reading: tokio::sync::Mutex<()>,
}

#[derive(Default)]
struct Kept {
    view: Branches,
    read: Option<Instant>,
    /// The first read did not work: it is over all the same.
    failed: bool,
    fetching: HashSet<Key>,
    /// What git said at the last fetch that did not work.
    errors: BTreeMap<Key, String>,
}

/// What one folder said.
enum Looked {
    Facts(Box<BranchFacts>),
    /// It did not answer in time, or could not be read.
    NotKnown,
    /// The host cannot be asked.
    NotListed,
    /// Not a folder of git, or not there any more.
    None,
}

impl BranchesState {
    fn lock(&self) -> std::sync::MutexGuard<'_, Kept> {
        self.kept.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The view, with what is going on right now.
    fn view(&self) -> Branches {
        let kept = self.lock();
        let mut view = kept.view.clone();
        view.reading = kept.read.is_none() && !kept.failed;
        for repo in &mut view.repos {
            let host = repo.host.clone().unwrap_or_else(|| LOCAL_HOST.into());
            let key = (host, repo.repo.clone());
            repo.fetching = kept.fetching.contains(&key);
            let failed = kept.errors.get(&key).cloned();
            repo.error = failed.or_else(|| repo.error.take());
        }
        view
    }
}

fn key(session: &Session) -> Key {
    let repo = match session.workspace_kind {
        WorkspaceKind::Scratch => String::new(),
        _ => session
            .repo_path
            .clone()
            .unwrap_or_else(|| session.path.clone()),
    };
    (session.host.clone(), repo)
}

fn line(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(200)
        .collect()
}

impl Engine {
    /// Answers at once with what is kept; `branches_changed` follows a read.
    pub(crate) async fn branches_list(&self) -> ApiResult {
        if self.branches_are_old() {
            let engine = self.arc();
            tokio::spawn(async move {
                if let Err(e) = engine.read_old_branches().await {
                    tracing::warn!("the branches are not read: {}", e.message);
                }
            });
        }
        to_value(&self.branches.view())
    }

    fn branches_are_old(&self) -> bool {
        let read = self.branches.lock().read;
        read.is_none_or(|at| at.elapsed() >= FRESH)
    }

    async fn read_old_branches(&self) -> Result<(), RpcError> {
        let _reading = self.branches.reading.lock().await;
        if !self.branches_are_old() {
            return Ok(());
        }
        let read = self.read_branches().await;
        if read.is_err() {
            let first = {
                let mut kept = self.branches.lock();
                let first = kept.read.is_none() && !kept.failed;
                kept.failed = true;
                first
            };
            // Who was told that it is being read is told that it no longer is.
            if first {
                self.bus.publish(&Event::BranchesChanged {});
            }
        }
        read
    }

    pub(crate) async fn branches_fetch(&self, p: BranchesFetch) -> ApiResult {
        let host = p.host.unwrap_or_else(|| LOCAL_HOST.into());
        let sessions = self.store.list_sessions().map_err(store_err)?;
        let wanted = (host.clone(), p.repo);
        if wanted.1.is_empty() || !sessions.iter().any(|s| key(s) == wanted) {
            return Err(not_found("repository"));
        }
        let ws = self.workspace(&host)?;
        ws.is_dir(&wanted.1)
            .await
            .map_err(|e| match host == LOCAL_HOST {
                true => rpc(error_code::CONFLICT, e.0),
                false => rpc(error_code::CONNECTOR_UNREACHABLE, e.0),
            })?;
        // The list is what the answer is made of.
        self.read_old_branches().await?;
        if !self.branches.lock().fetching.insert(wanted.clone()) {
            return Err(rpc(error_code::CONFLICT, "a fetch already runs there"));
        }
        let started = self.branches.view();
        let engine = self.arc();
        tokio::spawn(async move {
            let failed = match ws.fetch(&wanted.1).await {
                Ok(failed) => failed,
                Err(e) => Some(e.0),
            };
            let _reading = engine.branches.reading.lock().await;
            if let Err(e) = engine.read_branches().await {
                tracing::warn!("the branches are not read after a fetch: {}", e.message);
            }
            {
                let mut kept = engine.branches.lock();
                kept.fetching.remove(&wanted);
                match failed {
                    Some(why) => kept.errors.insert(wanted, line(&why)),
                    None => kept.errors.remove(&wanted),
                };
            }
            engine.bus.publish(&Event::BranchesChanged {});
        });
        to_value(&started)
    }

    async fn read_branches(&self) -> Result<(), RpcError> {
        let mut sessions = self.store.list_sessions().map_err(store_err)?;
        sessions.retain(|s| !s.path.is_empty());
        sessions.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.id.cmp(&b.id)));
        // Each folder once, however many agents work in it.
        let until = tokio::time::Instant::now() + ALL_LIMIT;
        let places = Arc::new(tokio::sync::Semaphore::new(AT_ONCE));
        let mut asked = HashMap::new();
        for session in &sessions {
            let with_base = session.workspace_kind != WorkspaceKind::Scratch;
            let folder = (session.host.clone(), session.path.clone(), with_base);
            if asked.contains_key(&folder) {
                continue;
            }
            let ws = self.workspace(&session.host);
            let (path, places) = (session.path.clone(), places.clone());
            let remote = session.host != LOCAL_HOST;
            let task = tokio::spawn(async move {
                let Ok(ws) = ws else {
                    return Looked::NotListed;
                };
                let look = async {
                    let _place = places.acquire().await;
                    tokio::time::timeout(LIMIT, ws.branch_facts(&path, with_base)).await
                };
                match tokio::time::timeout_at(until, look).await {
                    Ok(Ok(Ok(Some(facts)))) => Looked::Facts(Box::new(facts)),
                    Ok(Ok(Ok(None))) => Looked::None,
                    Ok(Ok(Err(_))) if remote => Looked::NotListed,
                    Ok(Ok(Err(_)) | Err(_)) | Err(_) => Looked::NotKnown,
                }
            });
            asked.insert(folder, task);
        }
        let mut looked = HashMap::new();
        for (folder, task) in asked {
            looked.insert(folder, task.await.map_err(internal)?);
        }

        let mut repos: BTreeMap<Key, RepoBranches> = BTreeMap::new();
        let mut not_listed = Vec::new();
        // Which agent's pull request merged a branch of a repository.
        let mut merged: HashMap<(Key, String), String> = HashMap::new();
        for session in &sessions {
            let with_base = session.workspace_kind != WorkspaceKind::Scratch;
            let folder = (session.host.clone(), session.path.clone(), with_base);
            let Some(looked) = looked.get(&folder) else {
                continue;
            };
            let key = key(session);
            let pull = self.pulls.view(&session.id).pull;
            if let Some(pull) = pull.as_ref().filter(|p| p.state == PullState::Merged) {
                merged.insert((key.clone(), pull.branch.clone()), session.id.clone());
            }
            let late = match looked {
                Looked::NotKnown => true,
                Looked::Facts(facts) => facts.late,
                _ => false,
            };
            let facts = match looked {
                Looked::Facts(facts) => Some(facts.as_ref().clone()),
                Looked::NotKnown => None,
                Looked::NotListed => {
                    if !not_listed.contains(&session.host) {
                        not_listed.push(session.host.clone());
                    }
                    continue;
                }
                // A worktree that is gone is still an agent's branch.
                Looked::None if session.workspace_kind == WorkspaceKind::Worktree => None,
                Looked::None => continue,
            };
            let repo = repos.entry(key.clone()).or_insert_with(|| RepoBranches {
                host: (key.0 != LOCAL_HOST).then(|| key.0.clone()),
                name: match key.1.trim_end_matches('/').rsplit('/').next() {
                    Some(name) if !name.is_empty() => line(name),
                    _ => "Scratch".into(),
                },
                repo: key.1.clone(),
                ..Default::default()
            });
            let mut row = BranchRow {
                session_id: session.id.clone(),
                pull: pull.map(|p| BranchPull {
                    number: p.number,
                    state: p.state,
                    url: p.url,
                }),
                ..Default::default()
            };
            if let Some(facts) = facts {
                repo.base = repo.base.take().or(facts.base.as_deref().map(line));
                repo.fetched_at = repo.fetched_at.max(facts.fetched_at);
                row.branch = facts.branch.as_deref().map(line);
                row.head = facts.head;
                (row.ahead, row.behind) = (facts.ahead, facts.behind);
                (row.unpushed, row.has_remote) = (facts.unpushed, facts.has_remote);
                (row.changed, row.untracked) = (facts.changed, facts.untracked);
                row.in_progress = facts.in_progress;
                row.last_commit = facts.last_commit.map(|(subject, at)| LastCommit {
                    subject: line(&subject),
                    at,
                });
            }
            if late {
                let folder = session.path.trim_end_matches('/').rsplit('/').next();
                let folder = line(folder.unwrap_or_default());
                repo.error = Some(format!("git did not answer in time in {folder}"));
            }
            repo.rows.push(row);
        }

        for (key, repo) in &mut repos {
            let on: Vec<(String, Option<String>)> = repo
                .rows
                .iter()
                .map(|r| (r.session_id.clone(), r.branch.clone()))
                .collect();
            for row in &mut repo.rows {
                let Some(branch) = row.branch.clone() else {
                    continue;
                };
                row.same_branch_as = on
                    .iter()
                    .filter(|(id, b)| *id != row.session_id && b.as_ref() == Some(&branch))
                    .map(|(id, _)| id.clone())
                    .collect();
                row.merged_by = merged
                    .get(&(key.clone(), branch))
                    .filter(|id| **id != row.session_id)
                    .cloned();
            }
        }
        let mut repos: Vec<RepoBranches> = repos.into_values().collect();
        repos.sort_by_key(|r| (r.name.to_lowercase(), r.host.clone()));
        let view = Branches {
            repos,
            not_listed,
            reading: false,
        };
        let changed = {
            let mut kept = self.branches.lock();
            // The first read too: who asked was answered before it.
            let changed = kept.read.is_none() || kept.view != view;
            kept.view = view;
            kept.read = Some(Instant::now());
            changed
        };
        if changed {
            self.bus.publish(&Event::BranchesChanged {});
        }
        Ok(())
    }
}
