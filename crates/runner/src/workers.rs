//! Who works inside an agent: its subagents and background commands, from the CLIs' own logs. They
//! are read on the computer that has them, and only what was added since the last look.

mod claude;
mod codex;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, VecDeque};
use std::io::{BufRead, BufReader, Seek, SeekFrom};
use std::path::Path;
use std::sync::{Arc, Mutex};
use switchyard_proto::{
    AgentKind, Worker, WorkerDetail, WorkerKind, WorkerState, WorkerStep, Workers,
};

/// The id of the agent itself.
pub const MAIN: &str = "main";
const TITLE: usize = 120;
const LINE: usize = 200;
const TASK: usize = 20_000;
const STEPS: usize = 30;

/// What Core knows about the agent itself.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkersAsk {
    pub id: String,
    pub agent: AgentKind,
    /// The CLI's own ids of the conversations, the current one last.
    pub conversations: Vec<String>,
    /// The agent's CLI runs now.
    pub alive: bool,
    /// When the run that lives now started: unfinished work from before it is gone.
    pub since: Option<DateTime<Utc>>,
    pub name: String,
    pub state: WorkerState,
    pub started_at: DateTime<Utc>,
    pub ended_at: Option<DateTime<Utc>>,
}

/// What was read of each session's logs before. One session's first, long look keeps no other
/// session waiting.
#[derive(Default)]
pub struct WorkerCache {
    sessions: Mutex<HashMap<String, Arc<Mutex<Option<Logs>>>>>,
}

enum Logs {
    Claude(Box<claude::Logs>),
    Codex(Box<codex::Logs>),
}

/// A log that got shorter than what was read of it: everything is read again.
struct Replaced;

enum Failed {
    Replaced,
    /// The logs are there and are not understood.
    Unknown,
}

impl From<Replaced> for Failed {
    fn from(_: Replaced) -> Self {
        Failed::Replaced
    }
}

struct Homes<'a> {
    claude: &'a Path,
    codex: &'a Path,
    data: &'a Path,
}

impl WorkerCache {
    pub fn workers(
        &self,
        claude_home: &Path,
        codex_home: &Path,
        data_dir: &Path,
        ask: &WorkersAsk,
    ) -> Workers {
        let homes = Homes {
            claude: claude_home,
            codex: codex_home,
            data: data_dir,
        };
        let found = self.look(&homes, ask, |logs| match logs {
            Logs::Claude(logs) => logs.workers(ask),
            Logs::Codex(logs) => logs.workers(ask),
        });
        match found {
            Some(workers) => Workers {
                supported: true,
                workers: ordered(workers),
            },
            None => Workers {
                supported: false,
                workers: Vec::new(),
            },
        }
    }

    /// The task and the latest steps of one worker; empty for one that is not there.
    pub fn detail(
        &self,
        claude_home: &Path,
        codex_home: &Path,
        data_dir: &Path,
        ask: &WorkersAsk,
        worker: &str,
    ) -> WorkerDetail {
        let homes = Homes {
            claude: claude_home,
            codex: codex_home,
            data: data_dir,
        };
        self.look(&homes, ask, |logs| match logs {
            Logs::Claude(logs) => logs.detail(ask, worker),
            Logs::Codex(logs) => logs.detail(worker),
        })
        .unwrap_or_default()
    }

    pub fn forget(&self, session_id: &str) {
        self.sessions.lock().unwrap().remove(session_id);
    }

    /// Reads what is new and hands the result to `then`; None when the logs are not understood.
    fn look<T>(&self, homes: &Homes, ask: &WorkersAsk, then: impl FnOnce(&Logs) -> T) -> Option<T> {
        // a plain id, or no file at all
        crate::ops::session_dir(homes.data, &ask.id)?;
        let empty: fn() -> Logs = match ask.agent {
            AgentKind::Claude => || Logs::Claude(Box::default()),
            AgentKind::Codex => || Logs::Codex(Box::default()),
            // It keeps no log of its workers that could be read.
            AgentKind::Opencode => return None,
        };
        let session = self
            .sessions
            .lock()
            .unwrap()
            .entry(ask.id.clone())
            .or_default()
            .clone();
        // A look that panicked left half of its state; the next one starts over.
        let mut slot = session.lock().unwrap_or_else(|poisoned| {
            let mut slot = poisoned.into_inner();
            *slot = None;
            slot
        });
        for _ in 0..2 {
            let logs = slot.get_or_insert_with(empty);
            let read = match logs {
                Logs::Claude(logs) => logs.read(homes.claude, ask),
                Logs::Codex(logs) => logs.read(homes, ask),
            };
            match read {
                Ok(()) => return Some(then(logs)),
                Err(Failed::Replaced) => *slot = None,
                Err(Failed::Unknown) => return None,
            }
        }
        None
    }
}

/// `main` first, then by start. A parent that is not there becomes `main`.
fn ordered(mut workers: Vec<Worker>) -> Vec<Worker> {
    let known: std::collections::HashSet<String> = workers.iter().map(|w| w.id.clone()).collect();
    for worker in &mut workers {
        if worker.id != MAIN
            && !worker
                .parent
                .as_ref()
                .is_some_and(|p| *p != worker.id && known.contains(p))
        {
            worker.parent = Some(MAIN.into());
        }
    }
    workers.sort_by(|a, b| {
        (a.id != MAIN, a.started_at, &a.id).cmp(&(b.id != MAIN, b.started_at, &b.id))
    });
    workers
}

/// What one agent's log says about it.
#[derive(Default)]
struct Activity {
    started: Option<DateTime<Utc>>,
    last: Option<DateTime<Utc>>,
    model: Option<String>,
    task: Option<String>,
    steps: VecDeque<WorkerStep>,
}

impl Activity {
    fn step(&mut self, at: Option<DateTime<Utc>>, text: &str) {
        let text = one_line(text, LINE);
        if text.is_empty() {
            return;
        }
        if self.steps.len() == STEPS {
            self.steps.pop_front();
        }
        self.steps.push_back(WorkerStep { at, text });
    }

    /// The first task it was given stays.
    fn asked(&mut self, text: &str) {
        if self.task.is_none() && !text.trim().is_empty() {
            self.task = Some(cut(text, TASK));
        }
    }

    fn newest(&self) -> Option<String> {
        self.steps.back().map(|s| s.text.clone())
    }

    fn detail(&self) -> WorkerDetail {
        WorkerDetail {
            task: self.task.clone(),
            steps: self.steps.iter().cloned().collect(),
        }
    }

    /// The box of the agent itself; its state is what Core says.
    fn main(&self, ask: &WorkersAsk) -> Worker {
        let over = matches!(
            ask.state,
            WorkerState::Done | WorkerState::Failed | WorkerState::Stopped
        );
        Worker {
            id: MAIN.into(),
            parent: None,
            kind: WorkerKind::Main,
            title: one_line(&ask.name, TITLE),
            role: None,
            model: self.model.clone(),
            state: ask.state,
            started_at: Some(ask.started_at),
            ended_at: over.then(|| ask.ended_at.or(self.last)).flatten(),
            activity: (ask.state == WorkerState::Running)
                .then(|| self.newest())
                .flatten(),
        }
    }
}

/// Unfinished work runs only in an agent that runs, and only if it was seen since its run began.
fn unfinished(ask: &WorkersAsk, last: Option<DateTime<Utc>>) -> WorkerState {
    let gone = ask
        .since
        .is_some_and(|since| last.is_some_and(|last| last < since));
    if ask.alive && !gone {
        WorkerState::Running
    } else {
        WorkerState::Stopped
    }
}

fn cut(text: &str, chars: usize) -> String {
    text.chars().take(chars).collect()
}

/// The first line that says something.
fn one_line(text: &str, chars: usize) -> String {
    let line = text.lines().map(str::trim).find(|l| !l.is_empty());
    cut(line.unwrap_or_default(), chars)
}

fn time_of(value: Option<&str>) -> Option<DateTime<Utc>> {
    value.and_then(|t| t.parse().ok())
}

/// `Read: /the/file`: the tool and the one input that says what it is about.
fn tool_step(name: &str, input: &Value) -> String {
    const KEYS: [&str; 13] = [
        "description",
        "summary",
        "file_path",
        "notebook_path",
        "pattern",
        "url",
        "query",
        "command",
        "cmd",
        "to",
        "task_id",
        "path",
        "prompt",
    ];
    let about = KEYS.iter().find_map(|key| match &input[*key] {
        Value::String(s) => Some(one_line(s, LINE)),
        // Codex gives a command as its arguments.
        Value::Array(words) => {
            let words: Vec<&str> = words.iter().filter_map(Value::as_str).collect();
            Some(one_line(&words.join(" "), LINE))
        }
        _ => None,
    });
    match about.filter(|a| !a.is_empty()) {
        Some(about) => format!("{name}: {about}"),
        None => name.to_string(),
    }
}

/// Hands every complete line after `offset` to `line` and moves `offset` behind it. A line that is
/// still being written is left for next time.
fn read_new(path: &Path, offset: &mut u64, mut line: impl FnMut(&[u8])) -> Result<(), Replaced> {
    let Ok(mut file) = std::fs::File::open(path) else {
        return Ok(());
    };
    let length = file.metadata().map(|m| m.len()).unwrap_or(0);
    if length < *offset {
        return Err(Replaced);
    }
    if length == *offset || file.seek(SeekFrom::Start(*offset)).is_err() {
        return Ok(());
    }
    let mut reader = BufReader::with_capacity(1 << 16, file);
    let mut bytes = Vec::new();
    loop {
        bytes.clear();
        match reader.read_until(b'\n', &mut bytes) {
            Ok(read) if read > 0 && bytes.ends_with(b"\n") => {
                line(&bytes);
                *offset += read as u64;
            }
            _ => return Ok(()),
        }
    }
}

#[cfg(test)]
mod tests;
