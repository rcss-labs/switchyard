//! `<data>/timeline.jsonl`: when a question to the owner, a subagent, a limit stop, circles and
//! the states of a pull request began and ended. Written from now, so that the timeline of a
//! later version is not empty on its first day.

use super::*;
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::PathBuf;
use switchyard_proto::{SessionState, WaitingReason};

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
}

pub(crate) struct TimelineLog {
    file: PathBuf,
    /// What has begun and not ended, by agent and kind, with what tells one from the next. Empty
    /// after a restart, when that is not known.
    open: Mutex<HashMap<(String, String), String>>,
}

impl TimelineLog {
    pub(crate) fn new(data_dir: &std::path::Path) -> Self {
        Self {
            file: data_dir.join("timeline.jsonl"),
            open: Mutex::default(),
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
            let key = (line.session_id.clone(), line.kind.clone());
            if line.end {
                open.remove(&key);
            } else if line.kind == PULL_REQUEST {
                open.insert(key, line.text.clone().unwrap_or_default());
            } else {
                open.insert(key, String::new());
            }
        }
        let new: String = kept.iter().map(|(raw, _)| format!("{raw}\n")).collect();
        if new.as_bytes() != bytes {
            if let Err(e) = super::own_file::write(&self.file, new.as_bytes()) {
                tracing::warn!("the timeline was not trimmed: {e}");
            }
        }
    }

    fn write(
        &self,
        at: DateTime<Utc>,
        session_id: &str,
        kind: &str,
        end: bool,
        text: Option<&str>,
    ) {
        let line = Line {
            at,
            session_id: session_id.to_string(),
            kind: kind.to_string(),
            end,
            text: text.map(|t| {
                let plain = switchyard_runner::ask::without_tokens(t);
                plain.chars().take(MOST_TEXT).collect()
            }),
        };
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
        let asks_in_terminal = session.state == SessionState::WaitingOnMe
            && session.waiting_reason == Some(WaitingReason::Terminal);
        let question = match &session.question {
            Some(q) => Some((q.id.clone(), Some(q.title.as_str()))),
            None => asks_in_terminal.then(|| (String::new(), None)),
        };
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
            match (open.get(&key).cloned(), state) {
                (None, Some((which, text))) => {
                    self.write(now, &session.id, kind, false, text);
                    open.insert(key, which);
                }
                (Some(_), None) => {
                    self.write(now, &session.id, kind, true, None);
                    open.remove(&key);
                }
                // Another question took the place of the one before.
                (Some(before), Some((which, text))) if before != which => {
                    if !before.is_empty() && !which.is_empty() {
                        self.write(now, &session.id, kind, true, None);
                        self.write(now, &session.id, kind, false, text);
                    }
                    open.insert(key, which);
                }
                _ => {}
            }
        }
    }

    pub(super) fn subagent(&self, session_id: &str, name: &str, end: bool, now: DateTime<Utc>) {
        let _one = self.open.lock().unwrap();
        self.write(now, session_id, "subagent", end, Some(name));
    }

    /// One line for each new state of the agent's pull request.
    pub(super) fn pull_request(&self, session_id: &str, state: &str, now: DateTime<Utc>) {
        let mut open = self.open.lock().unwrap();
        let key = (session_id.to_string(), PULL_REQUEST.to_string());
        if open.get(&key).is_none_or(|before| before != state) {
            self.write(now, session_id, PULL_REQUEST, false, Some(state));
            open.insert(key, state.to_string());
        }
    }
}
