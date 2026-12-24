//! `<data>/timeline.jsonl`: when a wait for the owner, a subagent, a limit stop, circles and
//! the states of a pull request began and ended, and when a tag or release first held the work. Written from now, so that the timeline of a
//! later version is not empty on its first day.

use super::*;
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::PathBuf;
use switchyard_proto::{PullRequest, PullState, SessionState, WaitingReason};

const KEPT: chrono::TimeDelta = chrono::TimeDelta::days(30);
const MOST_BYTES: usize = 20 << 20;
const MOST_TEXT: usize = 120;
const PULL_REQUEST: &str = "pull_request";

#[derive(Serialize, Deserialize)]
struct Line {
    at: DateTime<Utc>,
    session_id: String,
    kind: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    end: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    text: Option<String>,
    /// Of a `question` line: `question`, `terminal` or `interrupted`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    wait: Option<String>,
    /// Of a `pull_request`, `tag` or `release` line: `owner/name` and the pull request.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    repo: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    number: Option<u64>,
    /// Of the first line of a pull request that was not over: `opened` or `seen open`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    first: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    opened_at: Option<DateTime<Utc>>,
}

pub(crate) struct TimelineLog {
    file: PathBuf,
    /// What has begun and not ended, by agent and kind, with what tells one from the next. Empty
    /// after a restart, when that is not known.
    open: Mutex<HashMap<(String, String), String>>,
    /// Since when this Core has been looking.
    since: Mutex<Option<DateTime<Utc>>>,
}

/// What tells one pull request of an agent from another.
fn pull_key(repo: &str, number: u64) -> String {
    format!("{PULL_REQUEST} {repo}#{number}")
}

impl TimelineLog {
    pub(crate) fn new(data_dir: &std::path::Path) -> Self {
        Self {
            file: data_dir.join("timeline.jsonl"),
            open: Mutex::default(),
            since: Mutex::default(),
        }
    }

    pub(super) fn forget(&self, session_id: &str) {
        self.open
            .lock()
            .unwrap()
            .retain(|(session, _), _| session != session_id);
    }

    /// At Core's start: old and broken lines go, and what is still open is remembered.
    pub(super) fn trim(&self, now: DateTime<Utc>) {
        *self.since.lock().unwrap() = Some(now);
        let mut open = self.open.lock().unwrap();
        let Ok(bytes) = std::fs::read(&self.file) else {
            return;
        };
        let text = String::from_utf8_lossy(&bytes);
        let mut kept: Vec<(&str, Line)> = text
            .lines()
            .filter_map(|raw| Some((raw, serde_json::from_str::<Line>(raw).ok()?)))
            .filter(|(_, line)| now - line.at <= KEPT)
            .collect();
        let mut size: usize = kept.iter().map(|(raw, _)| raw.len() + 1).sum();
        let mut drop = 0;
        while size > MOST_BYTES {
            size -= kept[drop].0.len() + 1;
            drop += 1;
        }
        kept.drain(..drop);
        open.clear();
        for (_, line) in &kept {
            let named = line.repo.as_deref();
            let (kind, value) = match line.kind.as_str() {
                PULL_REQUEST => {
                    let kind = match (named, line.number) {
                        (Some(repo), Some(number)) => pull_key(repo, number),
                        // Written before a line named its pull request.
                        _ => PULL_REQUEST.to_string(),
                    };
                    (kind, line.text.clone().unwrap_or_default())
                }
                of @ ("tag" | "release") => {
                    let name = line.text.as_deref().unwrap_or_default();
                    let repo = named.unwrap_or_default();
                    (format!("{of} {repo} {name}"), String::new())
                }
                "question" => {
                    let wait = line.wait.as_deref().unwrap_or("question");
                    (line.kind.clone(), format!("{wait}\n"))
                }
                _ => (line.kind.clone(), String::new()),
            };
            let key = (line.session_id.clone(), kind);
            if line.end {
                open.remove(&key);
            } else {
                open.insert(key, value);
            }
        }
        let new: String = kept.iter().map(|(raw, _)| format!("{raw}\n")).collect();
        if new.as_bytes() != bytes {
            if let Err(e) = super::own_file::write(&self.file, new.as_bytes()) {
                tracing::warn!("the timeline was not trimmed: {e}");
            }
        }
    }

    fn line(at: DateTime<Utc>, session_id: &str, kind: &str, text: Option<&str>) -> Line {
        Line {
            at,
            session_id: session_id.to_string(),
            kind: kind.to_string(),
            end: false,
            text: text.map(|t| {
                let plain = switchyard_runner::ask::without_tokens(t);
                plain.chars().take(MOST_TEXT).collect()
            }),
            wait: None,
            repo: None,
            number: None,
            first: None,
            opened_at: None,
        }
    }

    fn write(&self, line: Line) {
        let written = serde_json::to_string(&line)
            .map_err(std::io::Error::from)
            .and_then(|json| {
                use std::os::unix::fs::OpenOptionsExt;
                let mut file = std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .mode(0o600)
                    .open(&self.file)?;
                file.write_all(format!("{json}\n").as_bytes())
            });
        if let Err(e) = written {
            tracing::warn!("a line of the timeline was not kept: {e}");
        }
    }

    /// The agent as its apps see it now.
    pub(super) fn observe(&self, session: &Session, now: DateTime<Utc>) {
        // What it waits for: the kind, what tells one from the next, and its words.
        let waits = session.state == SessionState::WaitingOnMe;
        let question = match (&session.question, &session.waiting_reason) {
            (Some(q), _) => Some(("question", q.id.clone(), Some(q.title.as_str()))),
            (None, Some(WaitingReason::Terminal)) if waits => {
                Some(("terminal", String::new(), None))
            }
            (None, Some(WaitingReason::Interrupted)) if waits => {
                Some(("interrupted", String::new(), None))
            }
            _ => None,
        };
        let question = question.map(|(wait, id, text)| (format!("{wait}\n{id}"), text));
        let states = [
            ("question", question),
            (
                "limit",
                session.limit_stop.as_ref().map(|_| (String::new(), None)),
            ),
            (
                "circles",
                session.circles.as_ref().map(|_| (String::new(), None)),
            ),
        ];
        let mut open = self.open.lock().unwrap();
        for (kind, state) in states {
            let key = (session.id.clone(), kind.to_string());
            // Of a question the value is its kind and, when known, its id.
            let line = |value: &str, end: bool, text: Option<&str>| {
                let mut line = Self::line(now, &session.id, kind, text);
                line.end = end;
                line.wait = value.split_once('\n').map(|(wait, _)| wait.to_string());
                line
            };
            match (open.get(&key).cloned(), state) {
                (None, Some((which, text))) => {
                    self.write(line(&which, false, text));
                    open.insert(key, which);
                }
                (Some(before), None) => {
                    self.write(line(&before, true, None));
                    open.remove(&key);
                }
                // Another wait took the place of the one before.
                (Some(before), Some((which, text))) if before != which => {
                    let parts = |v: &str| {
                        let (wait, id) = v.split_once('\n').unwrap_or((v, ""));
                        (wait.to_string(), id.to_string())
                    };
                    let ((was, old), (is, new)) = (parts(&before), parts(&which));
                    let another = !old.is_empty() && !new.is_empty() && old != new
                        || was != is && [&was, &is].iter().any(|w| *w == "interrupted")
                        // A question in place of one only the terminal showed: from now it
                        // has a reason and words of its own.
                        || was == "terminal" && is == "question";
                    if another {
                        self.write(line(&before, true, None));
                        self.write(line(&which, false, text));
                        open.insert(key, which);
                    } else if !new.is_empty() {
                        open.insert(key, which);
                    }
                }
                _ => {}
            }
        }
    }

    pub(super) fn subagent(&self, session_id: &str, name: &str, end: bool, now: DateTime<Utc>) {
        let _one = self.open.lock().unwrap();
        let mut line = Self::line(now, session_id, "subagent", Some(name));
        line.end = end;
        self.write(line);
    }

    /// One line for each new state of each of the agent's pull requests. `agent_since`: since
    /// when the agent is there.
    pub(super) fn pull_request(
        &self,
        session_id: &str,
        pull: &PullRequest,
        state: &str,
        opened_at: Option<DateTime<Utc>>,
        agent_since: DateTime<Utc>,
        now: DateTime<Utc>,
    ) {
        let since = self.since.lock().unwrap().unwrap_or(now).max(agent_since);
        let mut open = self.open.lock().unwrap();
        let key = (session_id.to_string(), pull_key(&pull.repo, pull.number));
        let before = open.get(&key).cloned();
        if before.as_deref() == Some(state) {
            return;
        }
        // A line of an earlier version, which did not name it, says this already.
        let unnamed = (session_id.to_string(), PULL_REQUEST.to_string());
        if before.is_none() && open.remove(&unnamed).as_deref() == Some(state) {
            open.insert(key, state.to_string());
            return;
        }
        let mut line = Self::line(now, session_id, PULL_REQUEST, Some(state));
        line.repo = Some(pull.repo.clone());
        line.number = Some(pull.number);
        let over = matches!(pull.state, PullState::Merged | PullState::Closed);
        if before.is_none() && !over {
            // Opened while this was looking; else it was there already.
            let here = opened_at.is_some_and(|at| at >= since);
            line.first = Some(if here { "opened" } else { "seen open" }.into());
            line.opened_at = opened_at;
        }
        self.write(line);
        open.insert(key, state.to_string());
    }

    /// A `tag` or `release` holds a merged pull request of the agent: said once.
    pub(super) fn holds(
        &self,
        session_id: &str,
        kind: &str,
        name: &str,
        pull: &PullRequest,
        now: DateTime<Utc>,
    ) {
        let mut line = Self::line(now, session_id, kind, Some(name));
        let name = line.text.clone().unwrap_or_default();
        let key = (
            session_id.to_string(),
            format!("{kind} {} {name}", pull.repo),
        );
        let mut open = self.open.lock().unwrap();
        if open.contains_key(&key) {
            return;
        }
        line.repo = Some(pull.repo.clone());
        line.number = Some(pull.number);
        self.write(line);
        open.insert(key, String::new());
    }

    /// Lines older than this are dropped, so what happened before it is not said again.
    pub(super) fn keeps(&self, at: DateTime<Utc>, now: DateTime<Utc>) -> bool {
        now - at <= KEPT
    }
}
