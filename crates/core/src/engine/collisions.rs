//! "Two agents, one file": what the worktrees of one repository changed, compared. Git only reads,
//! nothing is fetched, and the owner is only told.

use super::*;
use chrono::TimeDelta;
use ring::digest::{digest, SHA256};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;
use switchyard_proto::{
    Collision, CollisionDiff, CollisionLines, CollisionPatch, CollisionScope, CollisionSide,
    NoticeKind, PullState, WorkspaceKind,
};
use switchyard_workspace::git::{ChangedFile, Changes};

/// From the first write since the last look, and between two looks of one repository.
const LOOK_AFTER: TimeDelta = TimeDelta::minutes(2);

/// Changed by tools, not by hand: listed, never a notice.
const GENERATED: &[&str] = &[
    "Cargo.lock",
    "package-lock.json",
    "pnpm-lock.yaml",
    "yarn.lock",
    "go.sum",
];

#[derive(Default)]
struct Agent {
    changes: Option<Changes>,
    /// Why it is left out, or why what is shown of it is old.
    note: Option<String>,
    /// The last look that worked.
    seen_at: Option<DateTime<Utc>>,
    /// The first write since the last look.
    wrote_at: Option<DateTime<Utc>>,
}

/// Computer and repository.
type Repo = (String, String);

#[derive(Default)]
struct State {
    agents: HashMap<String, Agent>,
    looked: HashMap<Repo, DateTime<Utc>>,
    /// The files that differ between two starts.
    between: HashMap<(String, String), HashSet<String>>,
    cards: Vec<Collision>,
    /// What the cards were last made of.
    made_of: String,
}

/// What the owner made quiet and was told, in a file of its own.
#[derive(Default, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct Kept {
    /// By card: the agents it is fine for.
    pairs: BTreeMap<String, BTreeSet<String>>,
    /// Cards that are fine whoever changes the file.
    files: BTreeSet<String>,
    /// Card and two agents a notice was sent for.
    told: BTreeSet<String>,
}

pub(super) struct Collisions {
    file: PathBuf,
    state: Mutex<State>,
    kept: Mutex<Kept>,
}

impl Collisions {
    pub(super) fn load(data_dir: &Path) -> Self {
        let file = data_dir.join("collisions.json");
        let kept = super::own_file::read(&file);
        Self {
            file,
            state: Mutex::default(),
            kept: Mutex::new(kept),
        }
    }

    /// A tool call of the agent may have changed a file.
    pub(super) fn wrote(&self, id: &str, now: DateTime<Utc>) {
        let mut state = self.state.lock().unwrap();
        let agent = state.agents.entry(id.to_string()).or_default();
        agent.wrote_at.get_or_insert(now);
    }

    fn save(&self, kept: &Kept) -> std::io::Result<()> {
        super::own_file::write(&self.file, &serde_json::to_vec(kept)?)
    }

    /// An agent that was removed.
    pub(super) fn forget(&self, id: &str) {
        self.state.lock().unwrap().agents.remove(id);
        let mut kept = self.kept.lock().unwrap();
        let before = kept.clone();
        kept.pairs.retain(|_, agents| {
            agents.remove(id);
            !agents.is_empty()
        });
        kept.told.retain(|told| !told.contains(id));
        if *kept != before {
            if let Err(e) = self.save(&kept) {
                tracing::warn!("collisions.json not saved: {e}");
            }
        }
    }

    fn count(&self, session: &str) -> u32 {
        let state = self.state.lock().unwrap();
        let of_session = |c: &&Collision| c.sides.iter().any(|s| s.session_id == session);
        state
            .cards
            .iter()
            .filter(|c| !c.quiet)
            .filter(of_session)
            .count() as u32
    }
}

fn card_id(repo: &Repo, path: &str) -> String {
    let text = [repo.0.as_str(), &repo.1, path].join("\0");
    digest(&SHA256, text.as_bytes()).as_ref()[..12]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn generated(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    GENERATED.contains(&name) || name.ends_with(".lock") || name.ends_with(".snap")
}

/// The replaced lines of the start as git merges them: where lines were only added after line n,
/// nothing is replaced, `[n + 1, n]`.
fn hunks(file: &ChangedFile) -> impl Iterator<Item = [u32; 2]> + '_ {
    file.ranges
        .iter()
        .map(|range| match file.inserted.contains(&range[0]) {
            true if range[0] == range[1] => [range[0] + 1, range[1]],
            _ => *range,
        })
}

/// Git cannot merge changes that overlap or touch.
fn touch(a: &ChangedFile, b: &ChangedFile) -> bool {
    hunks(a).any(|x| hunks(b).any(|y| x[0] <= y[1] + 1 && y[0] <= x[1] + 1))
}

fn compare(
    path: &str,
    a: (&Changes, &ChangedFile),
    b: (&Changes, &ChangedFile),
    between: &HashMap<(String, String), HashSet<String>>,
) -> CollisionLines {
    if a.1.whole || b.1.whole {
        return CollisionLines::Collide;
    }
    if a.0.start != b.0.start {
        let pair = ordered(&a.0.start, &b.0.start);
        // Unknown also while the files between the two are not read.
        if between.get(&pair).is_none_or(|files| files.contains(path)) {
            return CollisionLines::Unknown;
        }
    }
    match touch(a.1, b.1) {
        true => CollisionLines::Collide,
        false => CollisionLines::Apart,
    }
}

fn ordered(a: &str, b: &str) -> (String, String) {
    let (a, b) = (a.to_string(), b.to_string());
    match a <= b {
        true => (a, b),
        false => (b, a),
    }
}

/// The cards of one repository. `agents` are in the order they were created.
fn cards_of(repo: &Repo, agents: &[Session], state: &State, now: DateTime<Utc>) -> Vec<Collision> {
    let mut files: BTreeMap<&str, Vec<(&Session, &Changes, &ChangedFile)>> = BTreeMap::new();
    for session in agents {
        let Some(changes) = state
            .agents
            .get(&session.id)
            .and_then(|a| a.changes.as_ref())
        else {
            continue;
        };
        for file in &changes.files {
            let sides = files.entry(&file.path).or_default();
            if sides.last().is_none_or(|(s, ..)| s.id != session.id) {
                sides.push((session, changes, file));
            }
        }
    }
    files.retain(|_, sides| sides.len() > 1);
    let card = |(path, sides): (&str, Vec<(&Session, &Changes, &ChangedFile)>)| {
        let mut lines = CollisionLines::Apart;
        for (at, a) in sides.iter().enumerate() {
            for b in &sides[at + 1..] {
                let found = compare(path, (a.1, a.2), (b.1, b.2), &state.between);
                lines = lines.max(found);
            }
        }
        // The one that is not in review yet, else the one that started later.
        let second = sides
            .iter()
            .rev()
            .find(|(s, ..)| s.state != SessionState::Review)
            .or(sides.last())
            .map(|(s, ..)| s.id.clone())
            .unwrap_or_default();
        let notes = sides.iter().filter_map(|(s, ..)| {
            let agent = state.agents.get(&s.id)?;
            agent.note.as_ref()?;
            let at = agent.seen_at?.to_rfc3339();
            Some(format!(
                "{} could not be read; shown as it was at {at}",
                s.name
            ))
        });
        Collision {
            id: card_id(repo, path),
            project: repo.1.clone(),
            host: (repo.0 != switchyard_proto::LOCAL_HOST).then(|| repo.0.clone()),
            path: path.to_string(),
            lines,
            second,
            found_at: now,
            quiet: false,
            generated: generated(path),
            notes: notes.collect(),
            sides: sides
                .iter()
                .map(|(s, _, file)| CollisionSide {
                    session_id: s.id.clone(),
                    name: s.name.clone(),
                    state: s.state,
                    branch: s.branch.clone().unwrap_or_default(),
                    ranges: file.ranges.clone(),
                    whole: file.whole,
                    pull_url: s.pr_url.clone(),
                })
                .collect(),
        }
    };
    files.into_iter().map(card).collect()
}

/// Agents share a repository only on one computer: two computers share no objects, and nothing
/// is fetched for this. Each list is in the order the agents were created.
fn by_repository(sessions: impl Iterator<Item = Session>) -> BTreeMap<Repo, Vec<Session>> {
    let mut repos: BTreeMap<Repo, Vec<Session>> = BTreeMap::new();
    for session in sessions {
        let Some(repo) = session.repo_path.clone() else {
            continue;
        };
        let key = (session.host.clone(), repo);
        repos.entry(key).or_default().push(session);
    }
    for agents in repos.values_mut() {
        agents.sort_by(|a, b| (a.created_at, &a.id).cmp(&(b.created_at, &b.id)));
    }
    repos
}

impl Engine {
    /// The agents whose worktrees are compared, by computer and repository.
    fn compared(&self) -> BTreeMap<Repo, Vec<Session>> {
        let working = |session: &Session| {
            let working = match session.state {
                SessionState::Running | SessionState::WaitingOnMe => true,
                SessionState::Review => {
                    let pull = self.pulls.view(&session.id).pull.map(|p| p.state);
                    session.pr_url.is_some()
                        && !matches!(pull, Some(PullState::Merged | PullState::Closed))
                }
                _ => false,
            };
            working && session.workspace_kind == WorkspaceKind::Worktree
        };
        let sessions = self.store.list_sessions().unwrap_or_default();
        by_repository(sessions.into_iter().filter(working))
    }

    /// One look: reads at most one repository that is due, and makes the cards again when what
    /// they are made of changed.
    async fn look_for_collisions(&self) {
        let repos = self.compared();
        let now = self.now();
        let due = {
            let mut state = self.collisions.state.lock().unwrap();
            let mut due = None;
            for (repo, agents) in repos.iter().filter(|(_, a)| a.len() > 1) {
                for session in agents {
                    let agent = state.agents.entry(session.id.clone()).or_default();
                    // One that was never read counts from now.
                    if agent.changes.is_none() && agent.note.is_none() {
                        agent.wrote_at.get_or_insert(now);
                    }
                }
                let rested = state
                    .looked
                    .get(repo)
                    .is_none_or(|at| now - *at >= LOOK_AFTER);
                let waited = agents.iter().any(|s| {
                    let wrote = state.agents.get(&s.id).and_then(|a| a.wrote_at);
                    wrote.is_some_and(|at| now - at >= LOOK_AFTER)
                });
                if rested && waited {
                    due = Some(repo.clone());
                    state.looked.insert(repo.clone(), now);
                    break;
                }
            }
            due
        };
        let looked = due.is_some();
        if let Some(repo) = due {
            self.read_worktrees(&repo, &repos[&repo]).await;
        }
        self.make_cards(&repos, looked);
    }

    async fn read_worktrees(&self, repo: &Repo, agents: &[Session]) {
        let Ok(workspace) = self.workspace(&repo.0) else {
            return;
        };
        for session in agents {
            let wrote = {
                let mut state = self.collisions.state.lock().unwrap();
                let agent = state.agents.entry(session.id.clone()).or_default();
                agent.wrote_at.take()
            };
            // The others keep their result.
            if wrote.is_none() {
                continue;
            }
            let base = session.base_branch.as_deref().unwrap_or("main");
            let found = workspace.changed_lines(&session.path, base).await;
            let now = self.now();
            let mut state = self.collisions.state.lock().unwrap();
            let agent = state.agents.entry(session.id.clone()).or_default();
            match found {
                Ok(Some(changes)) => {
                    agent.changes = Some(changes);
                    agent.note = None;
                    agent.seen_at = Some(now);
                }
                Ok(None) => {
                    agent.changes = None;
                    agent.note = Some("too much is changed to compare".into());
                }
                // What was read before stays, and it is read again.
                Err(e) => {
                    agent.note = Some(e.0);
                    agent.wrote_at = agent.wrote_at.or(wrote);
                }
            }
        }
        let starts: BTreeMap<String, String> = {
            let state = self.collisions.state.lock().unwrap();
            let start = |s: &Session| {
                let changes = state.agents.get(&s.id)?.changes.as_ref()?;
                Some((changes.start.clone(), s.path.clone()))
            };
            agents.iter().filter_map(start).collect()
        };
        for (a, path) in &starts {
            for b in starts.keys().filter(|b| *b > a) {
                let pair = (a.clone(), b.clone());
                let known = self
                    .collisions
                    .state
                    .lock()
                    .unwrap()
                    .between
                    .contains_key(&pair);
                if known {
                    continue;
                }
                if let Ok(files) = workspace.changed_between(path, a, b).await {
                    let files = files.into_iter().collect();
                    let mut state = self.collisions.state.lock().unwrap();
                    state.between.insert(pair, files);
                }
            }
        }
    }

    fn make_cards(&self, repos: &BTreeMap<Repo, Vec<Session>>, looked: bool) {
        // Everything of the sessions that a card shows.
        let of: String = repos
            .values()
            .flatten()
            .map(|s| format!("{} {:?} {:?} {}\n", s.id, s.state, s.pr_url, s.name))
            .collect();
        let now = self.now();
        let (before, after) = {
            let mut state = self.collisions.state.lock().unwrap();
            if !looked && state.made_of == of {
                return;
            }
            state.made_of = of;
            let mut cards: Vec<Collision> = repos
                .iter()
                .flat_map(|(repo, agents)| cards_of(repo, agents, &state, now))
                .collect();
            for card in &mut cards {
                if let Some(old) = state.cards.iter().find(|c| c.id == card.id) {
                    card.found_at = old.found_at;
                }
            }
            let before = std::mem::replace(&mut state.cards, cards);
            (before, state.cards.clone())
        };
        self.tell_collisions(before, after);
    }

    /// Marks the quiet cards, says what is new, and tells the apps what changed.
    fn tell_collisions(&self, before: Vec<Collision>, mut after: Vec<Collision>) {
        let mut notices = Vec::new();
        {
            let mut kept = self.collisions.kept.lock().unwrap();
            let was = kept.clone();
            for card in &mut after {
                let ids: BTreeSet<String> =
                    card.sides.iter().map(|s| s.session_id.clone()).collect();
                card.quiet = kept.files.contains(&card.id)
                    || kept
                        .pairs
                        .get(&card.id)
                        .is_some_and(|fine| ids.is_subset(fine));
                if card.quiet || card.generated || card.lines != CollisionLines::Collide {
                    continue;
                }
                let mut new = false;
                let ids: Vec<&String> = ids.iter().collect();
                for (at, a) in ids.iter().enumerate() {
                    for b in &ids[at + 1..] {
                        new |= kept.told.insert(format!("{} {a} {b}", card.id));
                    }
                }
                if new {
                    notices.push(card.clone());
                }
            }
            if *kept != was {
                if let Err(e) = self.collisions.save(&kept) {
                    tracing::warn!("collisions.json not saved: {e}");
                }
            }
        }
        self.collisions.state.lock().unwrap().cards = after.clone();
        if before == after {
            return;
        }
        self.bus.publish(&Event::CollisionsChanged {});
        let sides = before.iter().chain(&after).flat_map(|c| &c.sides);
        let sessions: BTreeSet<&str> = sides.map(|s| s.session_id.as_str()).collect();
        for id in sessions {
            let _ = self.update_session(id, |_| true);
        }
        for card in notices {
            let names: Vec<&str> = card.sides.iter().map(|s| s.name.as_str()).collect();
            self.bus.publish(&Event::Notice {
                kind: NoticeKind::AgentsSameFile,
                title: "Two agents, one file".into(),
                body: format!("{} is changed by {}", card.path, names.join(" and ")),
                session_id: Some(card.second.clone()),
                connector: None,
                question_id: None,
            });
        }
    }

    /// `Session.collisions`.
    pub(super) fn count_collisions_on(&self, session: &mut Session) {
        session.collisions = self.collisions.count(&session.id);
    }

    pub(super) fn collisions_list(&self) -> ApiResult {
        to_value(&self.collisions.state.lock().unwrap().cards)
    }

    pub(super) fn collisions_notes(&self) -> ApiResult {
        let names: HashMap<String, String> = self
            .compared()
            .into_values()
            .filter(|agents| agents.len() > 1)
            .flatten()
            .map(|s| (s.id, s.name))
            .collect();
        let state = self.collisions.state.lock().unwrap();
        let mut notes: Vec<String> = state
            .agents
            .iter()
            .filter_map(|(id, agent)| {
                let note = agent.note.as_ref()?;
                Some(format!("{} is left out: {note}", names.get(id)?))
            })
            .collect();
        notes.sort();
        to_value(&notes)
    }

    fn card(&self, id: &str) -> Result<Collision, RpcError> {
        let state = self.collisions.state.lock().unwrap();
        let found = state.cards.iter().find(|c| c.id == id).cloned();
        found.ok_or_else(|| not_found("card"))
    }

    pub(super) async fn collisions_diff(&self, id: &str) -> ApiResult {
        let card = self.card(id)?;
        let workspace =
            self.workspace(card.host.as_deref().unwrap_or(switchyard_proto::LOCAL_HOST))?;
        let mut sides = Vec::new();
        for side in &card.sides {
            let session = self.session(&side.session_id)?;
            let start = {
                let state = self.collisions.state.lock().unwrap();
                let agent = state.agents.get(&side.session_id);
                agent.and_then(|a| a.changes.as_ref().map(|c| c.start.clone()))
            };
            let Some(start) = start else { continue };
            let (patch, cut) = workspace
                .file_patch(&session.path, &start, &card.path)
                .await
                .map_err(|e| internal(e.0))?;
            sides.push(CollisionPatch {
                session_id: side.session_id.clone(),
                patch,
                cut,
            });
        }
        to_value(&CollisionDiff {
            path: card.path,
            sides,
        })
    }

    pub(super) fn collisions_quiet(&self, id: &str, scope: CollisionScope) -> ApiResult {
        let card = self.card(id)?;
        {
            let mut kept = self.collisions.kept.lock().unwrap();
            let mut next = kept.clone();
            match scope {
                CollisionScope::Pair => {
                    let ids = card.sides.iter().map(|s| s.session_id.clone());
                    next.pairs.entry(card.id.clone()).or_default().extend(ids);
                }
                CollisionScope::File => {
                    next.files.insert(card.id.clone());
                }
                CollisionScope::Undo => {
                    next.files.remove(&card.id);
                    next.pairs.remove(&card.id);
                }
            }
            self.collisions.save(&next).map_err(internal)?;
            *kept = next;
        }
        let cards = self.collisions.state.lock().unwrap().cards.clone();
        self.tell_collisions(cards.clone(), cards);
        self.collisions_list()
    }
}

pub(super) async fn collisions_loop(engine: Arc<Engine>) {
    let mut ticker = tokio::time::interval(engine.cfg.monitor_interval);
    let mut stop = engine.stop.subscribe();
    loop {
        tokio::select! {
            _ = ticker.tick() => engine.look_for_collisions().await,
            _ = stop.changed() => return,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agents_on_two_computers_are_not_compared() {
        let agent = |id: &str, host: &str| -> Session {
            serde_json::from_value(
                json!({"id": id, "name": id, "agent": "claude", "host": host,
                "workspace_kind": "worktree", "path": "/w", "repo_path": "/app",
                "tmux_target": "", "state": "running", "created_at": "2026-03-04T10:00:00Z"}),
            )
            .unwrap()
        };
        let agents = [agent("a", "local"), agent("b", "box"), agent("c", "local")];
        let repos = by_repository(agents.into_iter());
        let together: Vec<usize> = repos.values().map(Vec::len).collect();
        assert_eq!(together, [1, 2]);
    }
}
