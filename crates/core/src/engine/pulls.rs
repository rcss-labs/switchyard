//! The pull request of each agent (`pulls.*`): finding it, reading it, the notices, the message
//! to the agent and the two writes. GitHub itself is read in `switchyard_intake::pulls`.

use super::is_over;
use super::sessions::github_repo;
use super::ApiResult;
use super::{invalid, not_found, to_value, Engine};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap};
use std::fmt::Write as _;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use switchyard_intake::pulls::{GithubPulls, PullRead, PullRef, Seen};
use switchyard_intake::{IntakeError, Token};
use switchyard_proto::*;
use switchyard_workspace::branch::plain_base;

/// How often the loop looks for work.
const TICK: Duration = Duration::from_secs(5);
/// Between two reads while the panel is open or checks run, and otherwise.
const OFTEN: Duration = Duration::from_secs(30);
const RARELY: Duration = Duration::from_secs(300);
/// Looks for a pull request of a branch that found none, before Core stops asking.
const LOOKS: u32 = 8;
const LONGEST_BETWEEN_LOOKS: Duration = Duration::from_secs(3600);
/// Agents whose pull requests are asked for at the same time.
const AT_ONCE: usize = 4;
/// An open panel asks every 30 s; this long after the last time it counts as open.
const WATCHED_FOR: Duration = Duration::from_secs(70);
/// A merge or "ready for review" that was sent is not sent again within this.
const SENT_HOLDS: Duration = Duration::from_secs(60);
const MESSAGE_BYTES: usize = 48 * 1024;

#[derive(Default)]
struct Followed {
    seen: Seen,
    read: Option<PullRead>,
    problem: Option<String>,
    asked: Option<Instant>,
    /// When a pull request of its branch was last looked for.
    looked: Option<Instant>,
    /// Looks that found none since the agent last did something.
    looks: u32,
    active: Option<chrono::DateTime<chrono::Utc>>,
    watched: Option<Instant>,
    /// The write that was sent last, and when.
    sent: Option<(String, Instant)>,
}

/// What the owner was told about a pull request, kept over restarts.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Mark {
    url: String,
    /// The owner removed the address: Core does not look for one again.
    forgotten: bool,
    state: Option<PullState>,
    /// The commits for which each notice was given.
    checks: String,
    review: String,
    ready: String,
    reviews_seen: BTreeSet<String>,
    /// The merge was sent from here: the owner knows of it.
    merged_here: bool,
}

pub(crate) struct Pulls {
    followed: Mutex<HashMap<String, Followed>>,
    marks: Mutex<HashMap<String, Mark>>,
    file: PathBuf,
    /// One read or write at a time for each agent; one agent never waits for another.
    gates: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    /// Few reads in the background at once, as GitHub asks.
    background: Arc<tokio::sync::Semaphore>,
    /// GitHub limits requests until then.
    limited: Mutex<Option<Instant>>,
}

impl Pulls {
    pub(crate) fn load(data_dir: &std::path::Path) -> Self {
        let file = data_dir.join("pulls.json");
        let marks = std::fs::read(&file)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        Self {
            followed: Mutex::default(),
            marks: Mutex::new(marks),
            file,
            gates: Mutex::default(),
            background: Arc::new(tokio::sync::Semaphore::new(AT_ONCE)),
            limited: Mutex::default(),
        }
    }

    fn gate(&self, id: &str) -> Arc<tokio::sync::Mutex<()>> {
        let mut gates = self.gates.lock().unwrap();
        gates.entry(id.to_string()).or_default().clone()
    }

    /// How long GitHub still limits requests.
    pub(super) fn limit_left(&self) -> Option<Duration> {
        let until = (*self.limited.lock().unwrap())?;
        until.checked_duration_since(Instant::now())
    }

    /// Why nothing is asked of GitHub now, in words.
    pub(super) fn limit(&self) -> Option<IntakeError> {
        let until = (*self.limited.lock().unwrap())?;
        let left = until.checked_duration_since(Instant::now())?;
        Some(IntakeError::RateLimited {
            service: "github",
            // To the whole minute above, as it is said.
            retry_after: Duration::from_secs(left.as_secs().div_ceil(60) * 60),
        })
    }

    pub(super) fn note_limit(&self, error: &IntakeError) {
        if let IntakeError::RateLimited { retry_after, .. } = error {
            *self.limited.lock().unwrap() = Some(Instant::now() + *retry_after);
        }
    }

    /// Drops what is kept of agents that are gone.
    pub(crate) fn forget(&self, keep: impl Fn(&str) -> bool) {
        self.followed.lock().unwrap().retain(|id, _| keep(id));
        self.gates.lock().unwrap().retain(|id, _| keep(id));
        let mut marks = self.marks.lock().unwrap();
        let before = marks.len();
        marks.retain(|id, _| keep(id));
        if marks.len() != before {
            self.save(&marks);
        }
    }

    fn mark(&self, id: &str) -> Mark {
        let marks = self.marks.lock().unwrap();
        marks.get(id).cloned().unwrap_or_default()
    }

    fn set_mark(&self, id: &str, mark: Mark) {
        let mut marks = self.marks.lock().unwrap();
        marks.insert(id.to_string(), mark);
        self.save(&marks);
    }

    fn save(&self, marks: &HashMap<String, Mark>) {
        let text = serde_json::to_string(marks).unwrap_or_default();
        let next = self.file.with_extension("json.next");
        if let Err(e) =
            std::fs::write(&next, text).and_then(|()| std::fs::rename(&next, &self.file))
        {
            tracing::warn!("could not keep what was told about pull requests: {e}");
        }
    }

    fn with<T>(&self, id: &str, f: impl FnOnce(&mut Followed) -> T) -> T {
        let mut followed = self.followed.lock().unwrap();
        f(followed.entry(id.to_string()).or_default())
    }

    /// Whether the agent's pull request at `url` was seen merged or closed; known after a restart too.
    fn ended(&self, id: &str, url: &str) -> bool {
        let mark = self.mark(id);
        mark.url == url && over(mark.state)
    }

    pub(super) fn view(&self, id: &str) -> PullView {
        self.with(id, |f| PullView {
            session_id: id.to_string(),
            pull: f.read.as_ref().map(|r| r.pull.clone()),
            problem: f.problem.clone(),
        })
    }
}

impl Engine {
    /// The pull request of an agent as it was last read.
    pub(super) fn pull_known(&self, id: &str) -> Option<switchyard_proto::PullRequest> {
        self.pulls.view(id).pull
    }

    /// The pull request of an agent as it was last read, and the commit its merge made.
    pub(super) fn pull_read(
        &self,
        id: &str,
    ) -> Option<(switchyard_proto::PullRequest, Option<String>)> {
        self.pulls.with(id, |f| {
            let read = f.read.as_ref()?;
            Some((read.pull.clone(), read.merge_commit.clone()))
        })
    }
}

/// The one word of a pull request's state, for the timeline.
fn timeline_state(pull: &PullRequest) -> &'static str {
    let failed = pull.checks.iter().any(|c| c.state == CheckState::Failed);
    match pull.state {
        PullState::Merged => "merged",
        PullState::Closed => "closed",
        _ if failed => "checks failed",
        _ if pull.merge_state == Some(MergeState::Ready) => "ready to merge",
        _ if needs_you(pull) => "needs you",
        PullState::Draft => "draft",
        _ => "open",
    }
}

pub(crate) async fn follow_loop(engine: Arc<Engine>) {
    let mut stop = engine.stop.subscribe();
    loop {
        tokio::select! {
            _ = tokio::time::sleep(TICK) => {}
            _ = stop.changed() => return,
        }
        engine.follow_due().await;
    }
}

/// Without the words of GitHub being able to end the paste they are sent in.
fn plain(text: &str) -> String {
    text.replace("\r\n", "\n")
        .chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
        .collect()
}

fn quoted(text: &str) -> String {
    plain(text)
        .lines()
        .map(|line| format!("> {line}\n"))
        .collect()
}

fn problem_of(error: &IntakeError) -> String {
    match error {
        IntakeError::Status { status: 401, .. } => "GitHub no longer accepts the token.".into(),
        IntakeError::Status { status: 404, .. } => {
            "GitHub does not show this pull request to the saved token.".into()
        }
        other => other.to_string(),
    }
}

fn busy_checks(read: &Option<PullRead>) -> bool {
    read.as_ref().is_some_and(|r| {
        r.pull
            .checks
            .iter()
            .any(|c| matches!(c.state, CheckState::Running | CheckState::Queued))
    })
}

/// How long after the last look for a pull request of a branch the next one is due, after
/// `looks` that found none; `None` once Core has stopped looking by itself.
fn next_look(looks: u32) -> Option<Duration> {
    match looks {
        0 => Some(Duration::ZERO),
        n if n < LOOKS => Some((RARELY * 2u32.pow(n - 1)).min(LONGEST_BETWEEN_LOOKS)),
        _ => None,
    }
}

/// Whether the owner has something to do with it: the mark of the apps.
fn needs_you(pull: &PullRequest) -> bool {
    let open = matches!(pull.state, PullState::Open | PullState::Draft);
    open && (pull.changes_requested
        || !pull.threads.is_empty()
        || pull.merge_state == Some(MergeState::Ready)
        || pull.checks.iter().any(|c| c.state == CheckState::Failed))
}

fn over(state: Option<PullState>) -> bool {
    matches!(state, Some(PullState::Merged | PullState::Closed))
}

impl Engine {
    pub(super) async fn github_pulls(&self) -> Result<GithubPulls, String> {
        let secret = self.source_token(SourceKind::Github).await?;
        Ok(GithubPulls::new(
            self.http.clone(),
            Token::new(secret.expose()),
        ))
    }

    /// What an agent that finishes becomes: in review while its pull request is not known to be
    /// merged or closed.
    pub(super) fn state_when_finished(&self, id: &str, pr_url: Option<&str>) -> SessionState {
        match pr_url {
            Some(url) if !self.pulls.ended(id, url) => SessionState::Review,
            _ => SessionState::Done,
        }
    }

    /// An agent in review whose pull request is merged or closed is done.
    fn end_review(&self, id: &str) {
        // One that is being taken up again keeps its state, and the passwords that `done` deletes.
        // The next round looks again.
        let Ok(_busy) = self.mark_busy(id) else {
            return;
        };
        let ended = self.update_session(id, |s| {
            let url = s.pr_url.as_deref();
            let ends =
                s.state == SessionState::Review && url.is_some_and(|url| self.pulls.ended(id, url));
            if ends {
                s.state = SessionState::Done;
            }
            ends
        });
        if let Err(e) = ended {
            tracing::debug!(session = %id, "still in review: {}", e.message);
        }
    }

    /// Starts everything that is due now, each agent for itself.
    async fn follow_due(&self) {
        let Ok(sessions) = self.store.list_sessions() else {
            return;
        };
        self.pulls.forget(|id| sessions.iter().any(|s| s.id == id));
        // A pull request that is over is not read again, so its last read may not be what ends the
        // review: the agent was busy then, or an earlier version left it there.
        for session in &sessions {
            let url = session.pr_url.as_deref();
            if session.state == SessionState::Review
                && url.is_some_and(|url| self.pulls.ended(&session.id, url))
            {
                self.end_review(&session.id);
            }
        }
        if self.pulls.limit().is_some() {
            return;
        }
        for session in sessions {
            if session.state == SessionState::Preparing {
                continue;
            }
            let mark = self.pulls.mark(&session.id);
            // Still at work from the last time.
            if self.pulls.gate(&session.id).try_lock().is_err() {
                continue;
            }
            let (due, find) = self.pulls.with(&session.id, |f| {
                let watched = f.watched.is_some_and(|at| at.elapsed() < WATCHED_FOR);
                let every = match watched || busy_checks(&f.read) {
                    true => OFTEN,
                    false => RARELY,
                };
                let due = f.asked.is_none_or(|at| at.elapsed() >= every);
                if f.active != session.last_event_at {
                    f.active = session.last_event_at;
                    f.looks = f.looks.min(1);
                }
                let find = next_look(f.looks)
                    .is_some_and(|wait| f.looked.is_none_or(|at| at.elapsed() >= wait));
                (due, find)
            });
            let wanted = match &session.pr_url {
                // Followed to the end, finished agent or not.
                Some(url) => due && !self.pulls.ended(&session.id, url),
                None => {
                    find && session.state != SessionState::Done
                        && session.workspace_kind != WorkspaceKind::Scratch
                        && !mark.forgotten
                }
            };
            if !wanted {
                continue;
            }
            // Not started twice while it waits for its turn.
            self.pulls.with(&session.id, |f| match session.pr_url {
                Some(_) => f.asked = Some(Instant::now()),
                None => f.looked = Some(Instant::now()),
            });
            let engine = self.arc();
            tokio::spawn(async move {
                let Ok(_turn) = engine.pulls.background.clone().acquire_owned().await else {
                    return;
                };
                if session.pr_url.is_some() {
                    engine.follow(&session.id, false).await;
                } else if engine.discover(&session).await {
                    engine.follow(&session.id, true).await;
                }
            });
        }
    }

    /// Looks for a pull request of the branch that the agent pushed. True when one was found.
    async fn discover(&self, session: &Session) -> bool {
        self.pulls.with(&session.id, |f| {
            f.looked = Some(Instant::now());
            f.looks = f.looks.saturating_add(1);
        });
        let Ok(ws) = self.workspace(&session.host) else {
            return false;
        };
        let Ok(Some((origin, branch))) = ws.pushed_branch(&session.path).await else {
            return false;
        };
        // The branch it started from has its own pull request, which is not the agent's.
        if session.base_branch.as_deref().map(plain_base) == Some(branch.as_str()) {
            return false;
        }
        let Some(repo) = github_repo(&origin) else {
            return false;
        };
        let Ok(github) = self.github_pulls().await else {
            return false;
        };
        if self.pulls.limit().is_some() {
            return false;
        }
        let found = {
            let gate = self.pulls.gate(&session.id);
            let _one = gate.lock().await;
            github.find(&repo, &branch, session.created_at).await
        };
        match found {
            Ok(Some(pr)) => {
                let url = pr.url();
                self.update_session(&session.id, |s| {
                    // The owner may have stopped the following while GitHub was asked.
                    if s.pr_url.is_some() || self.pulls.mark(&session.id).forgotten {
                        return false;
                    }
                    s.pr_url = Some(url.clone());
                    true
                })
                .is_ok()
            }
            Ok(None) => false,
            Err(e) => {
                self.pulls.note_limit(&e);
                tracing::debug!(session = %session.id, "no pull request looked up: {e}");
                false
            }
        }
    }

    /// Reads the pull request of the session, gives the notices and tells the apps of a change.
    async fn follow(&self, id: &str, full: bool) {
        let gate = self.pulls.gate(id);
        let _one = gate.lock().await;
        self.follow_held(id, full).await;
    }

    /// [`Self::follow`] for one who holds the agent's gate.
    async fn follow_held(&self, id: &str, full: bool) {
        let Ok(session) = self.session(id) else {
            return;
        };
        let Some(pr) = session.pr_url.as_deref().and_then(PullRef::from_url) else {
            return;
        };
        let mut seen = self.pulls.with(id, |f| {
            f.asked = Some(Instant::now());
            // What was read of another pull request says nothing of this one.
            if f.read.as_ref().is_some_and(|r| r.pull.url != pr.url()) {
                f.read = None;
                f.seen = Seen::default();
            }
            f.seen.clone()
        });
        let read = match (self.pulls.limit(), self.github_pulls().await) {
            (Some(limit), _) => Err(problem_of(&limit)),
            (None, Ok(github)) => github.read(&pr, &mut seen, full).await.map_err(|e| {
                self.pulls.note_limit(&e);
                problem_of(&self.pulls.limit().unwrap_or(e))
            }),
            (None, Err(e)) => Err(e),
        };
        // The address may have changed or gone meanwhile: this says nothing of the new one.
        if self.session(id).map(|s| s.pr_url) != Ok(session.pr_url.clone()) {
            self.pulls.with(id, |f| {
                f.read = None;
                f.seen = Seen::default();
            });
            return;
        }
        let changed = self.pulls.with(id, |f| {
            f.seen = seen;
            match &read {
                Ok(read) => {
                    let same = f.read.as_ref().is_some_and(|old| {
                        let mut old = old.pull.clone();
                        old.fetched_at = read.pull.fetched_at;
                        old == read.pull
                    });
                    let recovered = f.problem.take().is_some();
                    f.read = Some(read.clone());
                    !same || recovered
                }
                Err(problem) => {
                    let new = f.problem.as_ref() != Some(problem);
                    f.problem = Some(problem.clone());
                    new
                }
            }
        });
        if let Ok(read) = &read {
            self.tell(&session, read);
            let state = timeline_state(&read.pull);
            let since = session.created_at;
            let opened = read.opened_at;
            self.timeline
                .pull_request(id, &read.pull, state, opened, since, self.now());
            self.needs_owner(id, needs_you(&read.pull));
            if over(Some(read.pull.state)) {
                self.end_review(id);
            }
        }
        if changed {
            let view = self.pulls.view(id);
            self.plan.touch();
            self.bus.publish(&Event::PullRequestChanged(Box::new(view)));
        }
    }

    /// Kept with the agent; its apps hear of a change.
    fn needs_owner(&self, id: &str, needs: bool) {
        let kept = self.update_session(id, |s| {
            let changed = s.pull_needs_you != needs;
            s.pull_needs_you = needs;
            changed
        });
        if let Err(e) = kept {
            tracing::debug!(session = %id, "not kept: {}", e.message);
        }
    }

    /// The notices, each once per commit.
    fn tell(&self, session: &Session, read: &PullRead) {
        let pull = &read.pull;
        let before = self.pulls.mark(&session.id);
        let mut mark = match before.url == pull.url {
            true => before,
            false => Mark {
                url: pull.url.clone(),
                ..Mark::default()
            },
        };
        let sha = &pull.head_sha;
        if matches!(pull.state, PullState::Open | PullState::Draft) {
            let failed: Vec<&str> = pull
                .checks
                .iter()
                .filter(|c| c.state == CheckState::Failed)
                .map(|c| c.name.as_str())
                .collect();
            if !failed.is_empty() && mark.checks != *sha {
                mark.checks = sha.clone();
                let body = plain(&failed.join(", "));
                self.notice(
                    NoticeKind::PullRequestChecks,
                    session,
                    "checks failed",
                    &body,
                );
            }
            let new = read
                .review_marks
                .iter()
                .any(|m| !mark.reviews_seen.contains(m));
            if new && mark.review != *sha {
                mark.review = sha.clone();
                self.notice(
                    NoticeKind::PullRequestReview,
                    session,
                    "a review arrived",
                    &plain(&pull.title),
                );
            }
            mark.reviews_seen.extend(read.review_marks.iter().cloned());
            if pull.merge_state == Some(MergeState::Ready) && mark.ready != *sha {
                mark.ready = sha.clone();
                self.notice(
                    NoticeKind::PullRequestReady,
                    session,
                    "ready to merge",
                    &plain(&pull.title),
                );
            }
        }
        let was_open = matches!(mark.state, Some(PullState::Open | PullState::Draft));
        if pull.state == PullState::Merged && was_open && !mark.merged_here {
            self.notice(
                NoticeKind::PullRequestMerged,
                session,
                "merged",
                &plain(&pull.title),
            );
        }
        mark.state = Some(pull.state);
        self.pulls.set_mark(&session.id, mark);
    }

    pub(super) async fn pulls_get(&self, p: PullsGet) -> ApiResult {
        let session = self.session(&p.id)?;
        let (stale, look) = self.pulls.with(&p.id, |f| {
            f.watched = Some(Instant::now());
            let stale = f.read.is_none() || f.asked.is_none_or(|at| at.elapsed() >= OFTEN);
            let look = f.looked.is_none_or(|at| at.elapsed() >= OFTEN);
            (stale, look)
        });
        if session.pr_url.is_none() {
            let may = session.workspace_kind != WorkspaceKind::Scratch
                && !self.pulls.mark(&p.id).forgotten;
            if may && (p.refresh || look) && self.discover(&session).await {
                self.follow(&p.id, true).await;
            }
        } else if p.refresh || stale {
            self.follow(&p.id, p.refresh).await;
        }
        to_value(&self.pulls.view(&p.id))
    }

    pub(super) async fn pulls_set_url(&self, p: PullsSetUrl) -> ApiResult {
        self.session(&p.id)?;
        let url = match p.url.as_deref().map(str::trim).filter(|u| !u.is_empty()) {
            None => None,
            Some(url) => Some(
                PullRef::from_url(url)
                    .ok_or_else(|| {
                        invalid("that is not the address of a pull request on github.com")
                    })?
                    .url(),
            ),
        };
        // After whatever reads or searches for this agent now, so that it cannot undo this.
        let gate = self.pulls.gate(&p.id);
        let _one = gate.lock().await;
        self.update_session(&p.id, |s| {
            s.pr_url = url.clone();
            s.pull_needs_you = false;
            self.pulls.set_mark(
                &p.id,
                Mark {
                    url: url.clone().unwrap_or_default(),
                    forgotten: url.is_none(),
                    ..Mark::default()
                },
            );
            true
        })?;
        self.pulls.with(&p.id, |f| {
            *f = Followed {
                watched: Some(Instant::now()),
                ..Followed::default()
            }
        });
        match url {
            Some(_) => self.follow_held(&p.id, true).await,
            None => {
                let view = self.pulls.view(&p.id);
                self.plan.touch();
                self.bus.publish(&Event::PullRequestChanged(Box::new(view)));
            }
        }
        to_value(&self.pulls.view(&p.id))
    }

    /// What was read of the session's pull request, reading it first when nothing was.
    async fn pull_of(&self, id: &str) -> Result<PullRead, RpcError> {
        self.session(id)?;
        if self.pulls.with(id, |f| f.read.is_none()) {
            self.follow(id, true).await;
        }
        let (read, problem) = self.pulls.with(id, |f| (f.read.clone(), f.problem.clone()));
        read.ok_or_else(|| {
            conflict(problem.unwrap_or_else(|| "the agent has no pull request".into()))
        })
    }

    pub(super) async fn pulls_log(&self, p: PullsLog) -> ApiResult {
        let read = self.pull_of(&p.id).await?;
        let check = read
            .pull
            .checks
            .iter()
            .find(|c| c.id == p.check_id)
            .ok_or_else(|| not_found("check"))?;
        to_value(&self.check_log(&read.pull.repo, check).await?)
    }

    async fn check_log(&self, repo: &str, check: &PullCheck) -> Result<CheckLog, RpcError> {
        let job = check
            .id
            .strip_prefix("job:")
            .and_then(|j| j.parse::<u64>().ok())
            .ok_or_else(|| invalid("only a check of GitHub Actions has a log"))?;
        let github = self.github_pulls().await.map_err(conflict)?;
        if let Some(limit) = self.pulls.limit() {
            return Err(conflict(limit.to_string()));
        }
        let log = github.log(repo, job).await.map_err(|e| {
            self.pulls.note_limit(&e);
            log_error(e)
        })?;
        Ok(CheckLog {
            check_id: check.id.clone(),
            step: log.step,
            text: log.text,
            truncated: log.truncated,
        })
    }

    /// The message about the chosen checks and conversations, as every app sends it.
    async fn message(&self, read: &PullRead, p: &PullsSend) -> Result<String, RpcError> {
        let pull = &read.pull;
        let checks: Vec<&PullCheck> = pull
            .checks
            .iter()
            .filter(|c| p.checks.contains(&c.id) || (p.all && c.state == CheckState::Failed))
            .collect();
        let threads: Vec<&ReviewThread> = pull
            .threads
            .iter()
            .filter(|t| p.all || p.threads.contains(&t.id))
            .collect();
        if checks.is_empty() && threads.is_empty() {
            return Err(invalid(
                "there is nothing to send: choose a check or a comment",
            ));
        }
        let mut out = format!(
            "Please look at what the pull request {} (branch {}, commit {}) still needs, fix it, \
             and push.\n",
            pull.url,
            plain(&pull.branch),
            pull.head_sha.chars().take(8).collect::<String>(),
        );
        if !checks.is_empty() {
            out.push_str("\n## Checks\n");
        }
        for check in checks {
            let _ = writeln!(
                out,
                "\n### {} ({})",
                plain(&check.name),
                match check.state {
                    CheckState::Failed => "failed",
                    CheckState::Running => "running",
                    CheckState::Queued => "queued",
                    CheckState::Passed => "passed",
                    CheckState::Skipped => "skipped",
                }
            );
            if let Some(url) = &check.url {
                let _ = writeln!(out, "{}", plain(url));
            }
            if !check.text.is_empty() {
                out.push_str(&quoted(&check.text));
            }
            if check.has_log && check.state == CheckState::Failed {
                match self.check_log(&pull.repo, check).await {
                    Ok(log) => {
                        let step = log.step.map(|s| format!(" of the step \"{}\"", plain(&s)));
                        let _ = writeln!(
                            out,
                            "Log{}:\n~~~~\n{}\n~~~~",
                            step.unwrap_or_default(),
                            plain(&log.text).replace("~~~~", "~~~")
                        );
                    }
                    Err(e) => {
                        let _ = writeln!(out, "(The log could not be read: {})", e.message);
                    }
                }
            }
        }
        if !threads.is_empty() {
            out.push_str("\n## Review comments\n");
        }
        for thread in threads {
            let line = thread.line.map(|l| format!(", line {l}"));
            let old = if thread.outdated {
                " (the code has changed since)"
            } else {
                ""
            };
            let _ = writeln!(
                out,
                "\n### {}{}{old}",
                plain(&thread.path),
                line.unwrap_or_default()
            );
            for comment in &thread.comments {
                let _ = writeln!(out, "{}:", plain(&comment.author));
                out.push_str(&quoted(&comment.body));
            }
        }
        if out.len() > MESSAGE_BYTES {
            let mut end = MESSAGE_BYTES;
            while !out.is_char_boundary(end) {
                end -= 1;
            }
            out.truncate(end);
            out.push_str("\n(Cut here: the rest is on the pull request.)\n");
        }
        Ok(out)
    }

    pub(super) async fn pulls_send(&self, p: PullsSend) -> ApiResult {
        let read = self.pull_of(&p.id).await?;
        let text = self.message(&read, &p).await?;
        let session = self.session(&p.id)?;
        let interrupted = session.waiting_reason == Some(WaitingReason::Interrupted);
        let (steps, continued) = match session.state {
            SessionState::Preparing => return Err(conflict("the agent is still being prepared")),
            SessionState::Running | SessionState::WaitingOnMe if !interrupted => {
                // A paste would answer what the agent asks.
                if self.questions.is_open(&p.id)
                    || session.waiting_reason == Some(WaitingReason::Terminal)
                {
                    return Err(conflict("the agent asks something; answer that first"));
                }
                let steps = vec![Step::Paste(text.clone()), Step::Key("enter".into())];
                (steps, false)
            }
            _ => {
                self.continue_with(&p.id, text.clone()).await?;
                (Vec::new(), true)
            }
        };
        to_value(&PullSend {
            text,
            steps,
            continued,
        })
    }

    /// Starts an agent that had ended again, with its conversation and `prompt`.
    pub(super) async fn continue_with(&self, id: &str, prompt: String) -> Result<(), RpcError> {
        let _busy = self
            .wait_until_free(id)
            .await
            .map_err(|_| conflict("the agent is busy"))?;
        // An agent that an agent opened here counts toward its limit when it is brought back,
        // as a retry is counted: the lock is held until it runs again.
        let openings = self.openings.of(LOCAL_HOST);
        let held = if self.counts_toward_agents_here(&self.session(id)?) {
            Some(openings.lock().await)
        } else {
            None
        };
        // Another may have continued it while this one waited.
        let session = self.session(id)?;
        let live = matches!(
            session.state,
            SessionState::Running | SessionState::WaitingOnMe
        );
        if live && session.waiting_reason != Some(WaitingReason::Interrupted) {
            return Err(conflict(
                "the agent was just continued; send again once it is ready",
            ));
        }
        if held.is_some() && is_over(session.state) {
            self.check_room_for_agents_here()?;
        }
        self.wanted_again(id);
        self.resume_with(id, false, Some(prompt))
            .await
            .map_err(|e| conflict(e.reason().to_string()))?;
        self.update_session(id, |s| {
            s.state = SessionState::Running;
            s.waiting_reason = None;
            s.interruption = None;
            s.failure_reason = None;
            s.ended_at = None;
            true
        })?;
        Ok(())
    }

    /// Sends one write, once. `what` names it, so that a second click does not send it again.
    async fn write_once(
        &self,
        id: &str,
        what: String,
        merge: bool,
        write: impl std::future::Future<Output = Result<(), IntakeError>>,
    ) -> ApiResult {
        let first = self.pulls.with(id, |f| {
            let held = f
                .sent
                .as_ref()
                .is_some_and(|(sent, at)| *sent == what && at.elapsed() < SENT_HOLDS);
            if !held {
                f.sent = Some((what.clone(), Instant::now()));
            }
            !held
        });
        if !first {
            return Err(conflict("that was already sent to GitHub"));
        }
        if let Some(limit) = self.pulls.limit() {
            self.pulls.with(id, |f| f.sent = None);
            return Err(conflict(limit.to_string()));
        }
        let merged_here = |here: bool| {
            if merge {
                let mut mark = self.pulls.mark(id);
                mark.merged_here = here;
                self.pulls.set_mark(id, mark);
            }
        };
        let outcome = {
            let gate = self.pulls.gate(id);
            let _one = gate.lock().await;
            // Before it is sent: a read right after may already see it merged.
            merged_here(true);
            let outcome = write.await;
            if outcome.is_err() {
                merged_here(false);
            }
            outcome
        };
        let problem = match outcome {
            Ok(()) => None,
            Err(e @ IntakeError::RateLimited { .. }) => {
                self.pulls.note_limit(&e);
                self.pulls.with(id, |f| f.sent = None);
                return Err(conflict(e.to_string()));
            }
            // GitHub said no: nothing happened, and it may be asked again.
            Err(IntakeError::Refused { reason, .. }) => {
                self.pulls.with(id, |f| f.sent = None);
                return Err(conflict(format!("GitHub refused: {reason}")));
            }
            Err(e @ IntakeError::Status { status, .. }) if status < 500 => {
                self.pulls.with(id, |f| f.sent = None);
                return Err(conflict(problem_of(&e)));
            }
            Err(e) => Some(format!(
                "GitHub did not answer ({e}). Look at the pull request before trying again."
            )),
        };
        self.follow(id, true).await;
        let mut view = self.pulls.view(id);
        view.problem = problem.or(view.problem);
        to_value(&view)
    }

    pub(super) async fn pulls_ready(&self, p: PullsReady) -> ApiResult {
        let id = &p.id;
        self.pull_of(id).await?;
        self.follow(id, true).await;
        let read = self.pull_of(id).await?;
        let shown = p.url.as_deref().map(PullRef::from_url);
        if shown.is_some_and(|url| url.map(|u| u.url()) != Some(read.pull.url.clone())) {
            return Err(conflict(
                "the pull request is another now; look at it again",
            ));
        }
        if read.pull.state != PullState::Draft {
            return Err(conflict("the pull request is not a draft"));
        }
        let github = self.github_pulls().await.map_err(conflict)?;
        let what = format!("ready {}", read.pull.url);
        self.write_once(id, what, false, github.ready(&read.node_id))
            .await
    }

    pub(super) async fn pulls_merge(&self, p: PullsMerge) -> ApiResult {
        self.pull_of(&p.id).await?;
        // As it is now, not as it was some minutes ago.
        self.follow(&p.id, true).await;
        let read = self.pull_of(&p.id).await?;
        let pull = &read.pull;
        if pull.state != PullState::Open {
            return Err(conflict("the pull request is not open"));
        }
        if pull.head_sha != p.head_sha {
            return Err(conflict(
                "the pull request has a new commit; look at it again",
            ));
        }
        if pull.merge_state == Some(MergeState::Conflicts) {
            return Err(conflict("the pull request has conflicts"));
        }
        let github = self.github_pulls().await.map_err(conflict)?;
        let what = format!("merge {} {}", pull.url, pull.head_sha);
        let write = github.merge(&read.node_id, &pull.head_sha, p.method);
        self.write_once(&p.id, what, true, write).await
    }
}

/// Why a log could not be read, with what GitHub says.
fn log_error(error: IntakeError) -> RpcError {
    let (status, said) = match &error {
        IntakeError::Status { status, .. } => (*status, String::new()),
        IntakeError::Refused { status, reason, .. } => (*status, format!(": {reason}")),
        _ => return conflict(error.to_string()),
    };
    match status {
        401 | 403 => RpcError {
            code: error_code::CONNECTOR_REFUSED,
            message: format!("GitHub does not let the saved token read this log{said}"),
            data: None,
        },
        404 | 410 => conflict(format!("GitHub has no log of this check any more{said}")),
        _ => conflict(format!("{error}{said}")),
    }
}

fn conflict(message: impl Into<String>) -> RpcError {
    RpcError {
        code: error_code::CONFLICT,
        message: message.into(),
        data: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_branch_without_a_pull_request_is_asked_about_less_and_less_and_then_not() {
        let minutes = |m: u64| Some(Duration::from_secs(60 * m));
        let waits: Vec<_> = (0..=LOOKS).map(next_look).collect();
        assert_eq!(waits[0], Some(Duration::ZERO));
        assert_eq!(
            waits[1..5],
            [minutes(5), minutes(10), minutes(20), minutes(40)]
        );
        assert_eq!(waits[5..8], [minutes(60), minutes(60), minutes(60)]);
        assert_eq!(waits[8], None);
    }
}
