//! Codex 0.163.0 (tag `rust-v0.163.0`): every thread has a rollout of its own. The first line of a
//! subagent's says who started it (`session_meta.source.subagent.thread_spawn`), and
//! `event_msg` lines say when its turns start and end. Background commands are not shown: their
//! end is not kept in a rollout.

use super::*;
use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;

#[derive(Default)]
pub(super) struct Logs {
    /// The agent's own rollouts by file name, which starts with the time, and how far each was
    /// read.
    own: BTreeMap<std::ffi::OsString, (PathBuf, u64)>,
    main: Thread,
    /// The first line of every other rollout that was looked at; None: not a subagent's.
    spawned: HashMap<PathBuf, Option<Spawn>>,
    threads: HashMap<String, Thread>,
    lines: u64,
    understood: bool,
}

#[derive(Clone)]
struct Spawn {
    thread: String,
    parent: String,
    nickname: Option<String>,
    role: Option<String>,
    /// Lines before this one are what a forked thread inherited.
    own_from: u64,
}

#[derive(Default)]
struct Thread {
    offset: u64,
    path: PathBuf,
    spawn: Option<Spawn>,
    says: Activity,
    /// What another agent told it to do.
    told: Option<String>,
    /// The last turn: how it stands and since when.
    turn: Option<(WorkerState, Option<DateTime<Utc>>)>,
}

impl Thread {
    fn take(&mut self, line: &Value) {
        let from = self.spawn.as_ref().map_or(0, |s| s.own_from);
        if line["ordinal"].as_u64().is_some_and(|o| o < from) {
            return;
        }
        let at = time_of(line["timestamp"].as_str());
        self.says.started = self.says.started.or(at);
        self.says.last = at.or(self.says.last);
        let payload = &line["payload"];
        let kind = payload["type"].as_str();
        match line["type"].as_str() {
            Some("turn_context") => {
                if let Some(model) = payload["model"].as_str() {
                    self.says.model = Some(model.to_string());
                }
            }
            Some("inter_agent_communication") => {
                let told = payload["content"].as_str().filter(|t| !t.trim().is_empty());
                if let (None, Some(told)) = (&self.told, told) {
                    self.told = Some(cut(told, TASK));
                }
            }
            Some("event_msg") => {
                let state = match kind {
                    Some("task_started" | "turn_started") => WorkerState::Running,
                    Some("task_complete" | "turn_complete") if payload["error"].is_null() => {
                        WorkerState::Done
                    }
                    Some("task_complete" | "turn_complete") => WorkerState::Failed,
                    Some("turn_aborted") => WorkerState::Stopped,
                    _ => return,
                };
                self.turn = Some((state, at));
            }
            Some("response_item") => match kind {
                Some("message") => {
                    let text = payload["content"]
                        .as_array()
                        .and_then(|c| c.iter().find_map(|b| b["text"].as_str()))
                        .unwrap_or_default();
                    match payload["role"].as_str() {
                        Some("assistant") => self.says.step(at, text),
                        // What Codex itself puts there starts with a tag or a heading.
                        Some("user") if !text.starts_with(['<', '#']) => self.says.asked(text),
                        _ => {}
                    }
                }
                Some("function_call") => {
                    let name = payload["name"].as_str().unwrap_or("tool");
                    let arguments = payload["arguments"].as_str().unwrap_or_default();
                    let arguments = serde_json::from_str(arguments).unwrap_or(Value::Null);
                    self.says.step(at, &tool_step(name, &arguments));
                }
                Some("custom_tool_call") => {
                    let name = payload["name"].as_str().unwrap_or("tool");
                    self.says.step(at, name);
                }
                Some("local_shell_call") => {
                    self.says.step(at, &tool_step("shell", &payload["action"]));
                }
                _ => {}
            },
            _ => {}
        }
    }

    fn task(&self) -> Option<String> {
        self.told.clone().or_else(|| self.says.task.clone())
    }
}

/// The first line of a rollout; None while it is still being written.
fn first_line(path: &Path) -> Option<Value> {
    let file = std::fs::File::open(path).ok()?;
    let mut bytes = Vec::new();
    BufReader::new(file).read_until(b'\n', &mut bytes).ok()?;
    if !bytes.ends_with(b"\n") {
        return None;
    }
    Some(serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

fn spawn_of(first: &Value) -> Option<Spawn> {
    let meta = &first["payload"];
    let spawn = &meta["source"]["subagent"]["thread_spawn"];
    let text = |value: &Value| value.as_str().map(str::to_string);
    Some(Spawn {
        thread: text(&meta["id"])?,
        parent: text(&spawn["parent_thread_id"])?,
        nickname: text(&spawn["agent_nickname"]),
        role: text(&spawn["agent_role"]),
        own_from: meta["subagent_history_start_ordinal"].as_u64().unwrap_or(0),
    })
}

impl Logs {
    pub(super) fn read(&mut self, homes: &Homes, ask: &WorkersAsk) -> Result<(), Failed> {
        let Some(session) = crate::ops::session_dir(homes.data, &ask.id) else {
            return Ok(());
        };
        let mut all = Vec::new();
        let old = session.join(".switchyard/sessions");
        crate::usage::collect_rollouts(&old, 0, &mut all);
        crate::usage::collect_rollouts(&homes.codex.join("sessions"), 0, &mut all);
        let endings: Vec<String> = ask
            .conversations
            .iter()
            .map(|c| format!("-{c}.jsonl"))
            .collect();
        for path in &all {
            let Some(name) = path.file_name() else {
                continue;
            };
            let named = name.to_string_lossy();
            if endings.iter().any(|e| named.ends_with(e)) {
                self.own
                    .entry(name.to_os_string())
                    .or_insert_with(|| (path.clone(), 0));
            }
        }
        for (path, offset) in self.own.values_mut() {
            let (main, lines, understood) = (&mut self.main, &mut self.lines, &mut self.understood);
            read_new(path, offset, |bytes| {
                *lines += 1;
                let line: Value = serde_json::from_slice(bytes).unwrap_or(Value::Null);
                if line["type"].is_string() {
                    *understood = true;
                    main.take(&line);
                }
            })?;
        }
        if self.lines > 0 && !self.understood {
            return Err(Failed::Unknown);
        }

        // A subagent's rollout is younger than the agent's first one.
        let Some(first) = self.own.keys().next().cloned() else {
            return Ok(());
        };
        for path in all {
            if path.file_name().is_none_or(|name| name < first.as_os_str())
                || self.spawned.contains_key(&path)
            {
                continue;
            }
            if let Some(line) = first_line(&path) {
                self.spawned.insert(path, spawn_of(&line));
            }
        }
        let mut family: HashSet<&str> = ask.conversations.iter().map(String::as_str).collect();
        loop {
            let found: Vec<(&PathBuf, &Spawn)> = self
                .spawned
                .iter()
                .filter_map(|(path, spawn)| Some((path, spawn.as_ref()?)))
                .filter(|(_, s)| {
                    family.contains(s.parent.as_str()) && !family.contains(s.thread.as_str())
                })
                .collect();
            if found.is_empty() {
                break;
            }
            for (path, spawn) in found {
                family.insert(&spawn.thread);
                self.threads
                    .entry(spawn.thread.clone())
                    .or_insert_with(|| Thread {
                        path: path.clone(),
                        spawn: Some(spawn.clone()),
                        ..Thread::default()
                    });
            }
        }
        for thread in self.threads.values_mut() {
            let (path, mut offset) = (thread.path.clone(), thread.offset);
            read_new(&path, &mut offset, |bytes| {
                if let Ok(line) = serde_json::from_slice(bytes) {
                    thread.take(&line);
                }
            })?;
            thread.offset = offset;
        }
        Ok(())
    }

    pub(super) fn workers(&self, ask: &WorkersAsk) -> Vec<Worker> {
        let mut workers = vec![self.main.says.main(ask)];
        for (id, thread) in &self.threads {
            let Some(spawn) = &thread.spawn else { continue };
            let says = &thread.says;
            let (state, ended_at) = match thread.turn {
                Some((WorkerState::Running, _)) | None => match unfinished(ask, says.last) {
                    WorkerState::Running => (WorkerState::Running, None),
                    state => (state, says.last),
                },
                Some(over) => over,
            };
            let task = thread.task();
            let title = task.as_deref().or(spawn.nickname.as_deref());
            let own_parent = self.threads.contains_key(&spawn.parent);
            workers.push(Worker {
                id: id.clone(),
                parent: own_parent.then(|| spawn.parent.clone()),
                kind: WorkerKind::Subagent,
                title: one_line(title.unwrap_or("subagent"), TITLE),
                role: spawn.role.clone(),
                model: says.model.clone(),
                state,
                started_at: says.started,
                ended_at,
                activity: (state == WorkerState::Running)
                    .then(|| says.newest())
                    .flatten(),
            });
        }
        workers
    }

    pub(super) fn detail(&self, worker: &str) -> WorkerDetail {
        if worker == MAIN {
            return self.main.says.detail();
        }
        self.threads
            .get(worker)
            .map(|thread| WorkerDetail {
                task: thread.task(),
                steps: thread.says.detail().steps,
            })
            .unwrap_or_default()
    }
}
