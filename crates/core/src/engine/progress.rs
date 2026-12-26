//! How far each agent is: the step lists and the last action, taken from the events its own hooks
//! report (docs/api.md, "Progress"). Every list is kept in a file of its session, so it survives a
//! restart, and every text of it is plain text.

use super::kinds::can;
use super::questions::agent_of;
use super::*;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use switchyard_proto::{
    HookEvent, Progress, ProgressList, ProgressStep, SessionProgress, SessionState, StepState,
    WaitingReason,
};
use tokio::time::Instant;

/// Characters of a step or of the last action.
const TEXT: usize = 200;
/// Steps of a list that are sent; `total` counts all.
const SENT_STEPS: usize = 100;
/// Steps of a list that are kept.
const KEPT_STEPS: usize = 2000;
const MAIN: &str = "main";
/// Lists of subagents that are kept besides that of the agent.
const SUBAGENTS: usize = 20;

#[derive(Default)]
pub(super) struct Board {
    /// Held only to read or change what is in memory, never over a disk.
    known: Mutex<HashMap<String, Entry>>,
    gate: Mutex<Gate>,
}

struct Entry {
    known: Known,
    /// What the files do not have yet.
    lists_unwritten: bool,
    activity_unwritten: bool,
    activity_written: Option<Instant>,
    /// A task writes the files, or will when the pace allows.
    writing: bool,
    later: bool,
    /// One writer of the files at a time; only the thread that writes waits for it.
    disk: Arc<Mutex<()>>,
}

impl Entry {
    fn new(known: Known) -> Self {
        Self {
            known,
            lists_unwritten: false,
            activity_unwritten: false,
            activity_written: None,
            writing: false,
            later: false,
            disk: Arc::default(),
        }
    }
}

impl Board {
    pub(super) fn forget(&self, session: &str) {
        let gone = self.known.lock().unwrap().remove(session);
        // A write that runs ends before the folder is removed.
        if let Some(gone) = gone {
            drop(gone.disk.lock().unwrap());
        }
        let mut gate = self.gate.lock().unwrap();
        gate.told.remove(session);
        gate.due.remove(session);
    }
}

/// When each session was last told, and which are to be told later.
#[derive(Default)]
struct Gate {
    told: HashMap<String, Instant>,
    due: HashSet<String>,
}

/// What is known of one session. `progress.json` holds it without the last action, which changes
/// with every tool call and is in `activity.json`.
#[derive(Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Known {
    lists: Vec<List>,
    #[serde(skip_serializing)]
    activity: Option<String>,
    #[serde(skip_serializing)]
    activity_at: Option<DateTime<Utc>>,
    working_since: Option<DateTime<Utc>>,
    /// The conversation started anew: the lists go with the next new step.
    stale: bool,
}

/// `activity.json`.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Activity {
    activity: Option<String>,
    activity_at: Option<DateTime<Utc>>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct List {
    worker: String,
    role: Option<String>,
    steps: Vec<Step>,
    updated_at: DateTime<Utc>,
}

/// A step that was updated before it was made has no text, and is not counted until it has one.
#[derive(Default, Clone, PartialEq, Serialize, Deserialize)]
struct Step {
    id: Option<String>,
    text: Option<String>,
    /// The "doing" words, shown while the step is in progress.
    doing: Option<String>,
    state: StepState,
}

impl List {
    fn counted(&self) -> impl Iterator<Item = &Step> {
        self.steps.iter().filter(|s| s.text.is_some())
    }

    fn step(&mut self, id: &str) -> Option<&mut Step> {
        self.steps.iter_mut().find(|s| s.id.as_deref() == Some(id))
    }
}

impl Known {
    fn list(&mut self, worker: &str, role: Option<String>, now: DateTime<Utc>) -> &mut List {
        let at = match self.lists.iter().position(|l| l.worker == worker) {
            Some(at) => at,
            None => {
                // `main` stands first.
                let at = if worker == MAIN { 0 } else { self.lists.len() };
                self.lists.insert(
                    at,
                    List {
                        worker: worker.into(),
                        role: None,
                        steps: Vec::new(),
                        updated_at: now,
                    },
                );
                at
            }
        };
        let list = &mut self.lists[at];
        list.role = role.or(list.role.take());
        list.updated_at = now;
        self.cap(worker);
        let at = self.lists.iter().position(|l| l.worker == worker);
        &mut self.lists[at.expect("the list that was just touched")]
    }

    /// Keeps the lists of the last subagents: finished ones go first, the oldest of them.
    fn cap(&mut self, touched: &str) {
        while self.lists.iter().filter(|l| l.worker != MAIN).count() > SUBAGENTS {
            let finished = |l: &List| l.counted().all(|s| s.state == StepState::Done);
            let oldest = self
                .lists
                .iter()
                .enumerate()
                .filter(|(_, l)| l.worker != MAIN && l.worker != touched)
                .min_by_key(|(_, l)| (!finished(l), l.updated_at));
            let Some((at, _)) = oldest else { return };
            self.lists.remove(at);
        }
    }

    /// The list that has this step: the worker's own first.
    fn holding(&mut self, worker: &str, id: &str) -> Option<&mut Step> {
        let has = |l: &List| l.steps.iter().any(|s| s.id.as_deref() == Some(id));
        let at = self
            .lists
            .iter()
            .position(|l| l.worker == worker && has(l))
            .or_else(|| self.lists.iter().position(has))?;
        self.lists[at].step(id)
    }

    fn apply(&mut self, event: &HookEvent, folder: &str, steps: bool, now: DateTime<Utc>) {
        let payload = &event.payload;
        let subagent = agent_of(payload);
        let worker = subagent.clone().unwrap_or_else(|| MAIN.into());
        let role = subagent
            .as_ref()
            .and_then(|_| payload["agent_type"].as_str())
            .map(line);
        match event.event.as_str() {
            "UserPromptSubmit" if subagent.is_none() => self.working_since = Some(now),
            "Stop" | "StopFailure" | "Interrupt" | "SessionEnd" if subagent.is_none() => {
                self.working_since = None
            }
            "SessionStart" => {
                // A compaction and a resumed conversation keep their list.
                let source = payload["source"].as_str();
                if !matches!(source, Some("compact" | "resume")) && !self.lists.is_empty() {
                    self.stale = true;
                }
            }
            "PostToolUse" | "PostToolUseFailure" => {
                let Some(tool) = payload["tool_name"].as_str() else {
                    return;
                };
                let input = &payload["tool_input"];
                let done = steps && event.event == "PostToolUse";
                match tool {
                    "TaskCreate" if done => {
                        self.create(&worker, role, input, &payload["tool_response"], now)
                    }
                    "TaskUpdate" if done => self.update(&worker, role, input, now),
                    "TodoWrite" if done => {
                        self.replace(&worker, role, &input["todos"], "content", now)
                    }
                    "update_plan" if done => {
                        self.replace(&worker, role, &input["plan"], "step", now)
                    }
                    "TaskCreate" | "TaskUpdate" | "TaskList" | "TaskGet" | "TodoWrite"
                    | "update_plan" | "ToolSearch" => {}
                    tool => {
                        self.activity = Some(action(tool, input, folder));
                        self.activity_at = Some(now);
                    }
                }
            }
            "TaskCreated" => {
                if let (Some(id), Some(subject)) =
                    (id_in(payload), payload["task_subject"].as_str())
                {
                    if let Some(step) = self.holding(&worker, &id) {
                        step.text.get_or_insert_with(|| line(subject));
                    }
                }
            }
            "TaskCompleted" => {
                if let Some(id) = id_in(payload) {
                    if let Some(step) = self.holding(&worker, &id) {
                        step.state = StepState::Done;
                    }
                }
            }
            _ => {}
        }
    }

    fn create(
        &mut self,
        worker: &str,
        role: Option<String>,
        input: &Value,
        response: &Value,
        now: DateTime<Utc>,
    ) {
        let Some(subject) = input["subject"].as_str() else {
            return;
        };
        let Some(id) = id_in(&response["task"]).or_else(|| id_in(response)) else {
            return;
        };
        if std::mem::take(&mut self.stale) {
            self.lists.clear();
        }
        let list = self.list(worker, role, now);
        // An id given again is a new list.
        if list.step(&id).is_some_and(|s| s.text.is_some()) {
            list.steps.clear();
        }
        let text = Some(line(subject));
        let doing = input["activeForm"].as_str().map(line);
        let room = list.steps.len() < KEPT_STEPS;
        match list.step(&id) {
            Some(early) => {
                early.text = text;
                early.doing = doing;
            }
            None if room => list.steps.push(Step {
                id: Some(id),
                text,
                doing,
                state: StepState::Pending,
            }),
            None => {}
        }
    }

    fn update(&mut self, worker: &str, role: Option<String>, input: &Value, now: DateTime<Utc>) {
        let Some(id) = id_in(input) else {
            return;
        };
        let status = input["status"].as_str();
        if status == Some("deleted") {
            for list in &mut self.lists {
                list.steps.retain(|s| s.id.as_deref() != Some(&id));
            }
            return;
        }
        if self.holding(worker, &id).is_none() {
            let list = self.list(worker, role, now);
            if list.steps.len() >= KEPT_STEPS {
                return;
            }
            list.steps.push(Step {
                id: Some(id.clone()),
                ..Step::default()
            });
        }
        let Some(step) = self.holding(worker, &id) else {
            return;
        };
        if let Some(state) = status.and_then(state_of) {
            step.state = state;
        }
        if let (true, Some(subject)) = (step.text.is_some(), input["subject"].as_str()) {
            step.text = Some(line(subject));
        }
        if let Some(doing) = input["activeForm"].as_str() {
            step.doing = Some(line(doing));
        }
    }

    /// `TodoWrite` and `update_plan` give the whole list.
    fn replace(
        &mut self,
        worker: &str,
        role: Option<String>,
        steps: &Value,
        key: &str,
        now: DateTime<Utc>,
    ) {
        let Some(steps) = steps.as_array() else {
            return;
        };
        let steps = steps
            .iter()
            .take(KEPT_STEPS)
            .filter_map(|s| {
                Some(Step {
                    id: None,
                    text: Some(line(s[key].as_str()?)),
                    doing: s["activeForm"].as_str().map(line),
                    state: state_of(s["status"].as_str()?)?,
                })
            })
            .collect();
        self.stale = false;
        self.list(worker, role, now).steps = steps;
    }

    fn shown(&self) -> Progress {
        let main = self.lists.iter().find(|l| l.worker == MAIN);
        let steps = || main.into_iter().flat_map(List::counted);
        let count = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
        Progress {
            working_since: self.working_since,
            done: count(steps().filter(|s| s.state == StepState::Done).count()),
            total: count(steps().count()),
            current: steps()
                .find(|s| s.state == StepState::InProgress)
                .and_then(|s| s.doing.clone().or_else(|| s.text.clone())),
            activity: self.activity.clone(),
            activity_at: self.activity_at,
            has_list: steps().next().is_some(),
        }
    }

    fn whole(&self) -> SessionProgress {
        let lists = self
            .lists
            .iter()
            .map(|list| ProgressList {
                worker: list.worker.clone(),
                role: list.role.clone(),
                steps: list
                    .counted()
                    .take(SENT_STEPS)
                    .map(|s| ProgressStep {
                        text: s.text.clone().unwrap_or_default(),
                        state: s.state,
                    })
                    .collect(),
                updated_at: list.updated_at,
            })
            .filter(|list| !list.steps.is_empty())
            .collect();
        SessionProgress {
            lists,
            activity: self.activity.clone(),
        }
    }
}

fn state_of(status: &str) -> Option<StepState> {
    match status {
        "pending" => Some(StepState::Pending),
        "in_progress" => Some(StepState::InProgress),
        "completed" => Some(StepState::Done),
        _ => None,
    }
}

/// A task id, under any of the names the hooks give it.
fn id_in(value: &Value) -> Option<String> {
    ["taskId", "task_id", "id"]
        .iter()
        .find_map(|key| match &value[*key] {
            Value::String(id) if !id.is_empty() => Some(id.clone()),
            Value::Number(id) => Some(id.to_string()),
            _ => None,
        })
}

/// One line of at most `TEXT` characters.
fn line(text: &str) -> String {
    let plain = text.split(|c: char| c.is_control()).collect::<Vec<_>>();
    plain.join(" ").trim().chars().take(TEXT).collect()
}

/// The words for the last tool call.
fn action(tool: &str, input: &Value, folder: &str) -> String {
    let path = || {
        let path = input["file_path"]
            .as_str()
            .or_else(|| input["notebook_path"].as_str())
            .unwrap_or_default();
        path.strip_prefix(folder)
            .and_then(|rest| rest.strip_prefix('/'))
            .unwrap_or(path)
            .to_string()
    };
    let command = || {
        let command = input["command"].as_str().unwrap_or_default();
        command
            .trim()
            .lines()
            .next()
            .unwrap_or_default()
            .to_string()
    };
    line(&match tool {
        "Bash" => format!("Runs: {}", command()),
        "Edit" | "MultiEdit" | "NotebookEdit" => format!("Edits {}", path()),
        "Write" => format!("Writes {}", path()),
        "Read" => format!("Reads {}", path()),
        // Codex: the patch names its files.
        "apply_patch" => {
            let patch = input["command"].as_str().unwrap_or_default();
            let file = patch.lines().find_map(|l| {
                ["*** Add File: ", "*** Update File: ", "*** Delete File: "]
                    .iter()
                    .find_map(|head| l.strip_prefix(head))
            });
            format!("Edits {}", file.unwrap_or("files"))
        }
        "Agent" | "Task" => "Waits for a subagent".to_string(),
        other => format!("Uses {other}"),
    })
}

fn write(file: &Path, what: &impl Serialize) {
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    let Some(dir) = file.parent() else { return };
    let new = file.with_extension("new");
    let written = std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
        .and_then(|()| {
            std::fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .mode(0o600)
                .open(&new)
        })
        .and_then(|out| Ok(serde_json::to_writer(out, what)?))
        .and_then(|()| std::fs::rename(&new, file));
    if let Err(e) = written {
        tracing::warn!("the progress of a session is not kept: {e}");
    }
}

fn read<T: serde::de::DeserializeOwned + Default>(file: &Path) -> T {
    std::fs::read(file)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

impl Engine {
    fn progress_dir(&self, session: &str) -> PathBuf {
        self.cfg.data_dir.join("sessions").join(session)
    }

    /// Runs `look` on what is known of a session, read from its files the first time.
    fn knowing<T>(&self, session: &str, look: impl FnOnce(&mut Entry) -> T) -> T {
        if !self.progress.known.lock().unwrap().contains_key(session) {
            let dir = self.progress_dir(session);
            let mut known: Known = read(&dir.join("progress.json"));
            let activity: Activity = read(&dir.join("activity.json"));
            known.activity = activity.activity;
            known.activity_at = activity.activity_at;
            let mut all = self.progress.known.lock().unwrap();
            all.entry(session.to_string())
                .or_insert_with(|| Entry::new(known));
        }
        let mut all = self.progress.known.lock().unwrap();
        let entry = all
            .entry(session.to_string())
            .or_insert_with(|| Entry::new(Known::default()));
        look(entry)
    }

    /// Writes what the files of a session do not have yet. Blocks, on the disk alone.
    fn write_progress(&self, session: &str) {
        let of = |all: &HashMap<String, Entry>| all.get(session).map(|e| e.disk.clone());
        let Some(disk) = of(&self.progress.known.lock().unwrap()) else {
            return;
        };
        let _one = disk.lock().unwrap();
        let (lists, activity) = {
            let mut all = self.progress.known.lock().unwrap();
            // Forgotten meanwhile.
            let Some(entry) = all.get_mut(session) else {
                return;
            };
            let lists = std::mem::take(&mut entry.lists_unwritten).then(|| entry.known.clone());
            let activity = std::mem::take(&mut entry.activity_unwritten).then(|| {
                entry.activity_written = Some(Instant::now());
                Activity {
                    activity: entry.known.activity.clone(),
                    activity_at: entry.known.activity_at,
                }
            });
            (lists, activity)
        };
        let dir = self.progress_dir(session);
        if let Some(lists) = lists {
            write(&dir.join("progress.json"), &lists);
        }
        if let Some(activity) = activity {
            write(&dir.join("activity.json"), &activity);
        }
    }

    /// Has the files written, off the path of the hook: changed lists at once, a new last action
    /// alone at the pace of the updates.
    fn keep_progress(&self, session: &str) {
        let pace = self.cfg.progress_interval;
        let wait = self.knowing(session, |entry| {
            if entry.writing {
                return None;
            }
            let due = entry.activity_written.map(|at| at + pace);
            let wait = due
                .filter(|_| !entry.lists_unwritten)
                .and_then(|due| due.checked_duration_since(Instant::now()))
                .filter(|wait| !wait.is_zero());
            match wait {
                Some(_) if entry.later => return None,
                Some(_) => entry.later = true,
                None if entry.lists_unwritten || entry.activity_unwritten => entry.writing = true,
                None => return None,
            }
            Some(wait)
        });
        let Some(wait) = wait else { return };
        let engine = self.arc();
        let session = session.to_string();
        tokio::spawn(async move {
            if let Some(wait) = wait {
                tokio::time::sleep(wait).await;
                engine.knowing(&session, |entry| entry.later = false);
                engine.keep_progress(&session);
                return;
            }
            let (writer, id) = (engine.clone(), session.clone());
            let _ = tokio::task::spawn_blocking(move || writer.write_progress(&id)).await;
            engine.knowing(&session, |entry| entry.writing = false);
            // What changed while it was written.
            engine.keep_progress(&session);
        });
    }

    /// Everything that is not written yet, before Core ends.
    pub(super) fn progress_flush(&self) {
        let unwritten: Vec<String> = {
            let all = self.progress.known.lock().unwrap();
            all.iter()
                .filter(|(_, e)| e.writing || e.lists_unwritten || e.activity_unwritten)
                .map(|(id, _)| id.clone())
                .collect()
        };
        for session in unwritten {
            self.write_progress(&session);
        }
    }

    pub(super) fn progress_event(&self, session: &Session, event: &HookEvent) {
        let now = self.now();
        let steps = can(session.agent).steps;
        let changed = self.knowing(&session.id, |entry| {
            let before = entry.known.clone();
            entry.known.apply(event, &session.path, steps, now);
            let known = &entry.known;
            let lists = known.lists != before.lists
                || known.working_since != before.working_since
                || known.stale != before.stale;
            let activity =
                known.activity != before.activity || known.activity_at != before.activity_at;
            entry.lists_unwritten |= lists;
            entry.activity_unwritten |= activity;
            lists || activity
        });
        if changed {
            self.keep_progress(&session.id);
            self.tell_progress(&session.id);
        }
    }

    /// A new run: what the last one was working on is over.
    pub(super) fn progress_run_began(&self, session: &str) {
        self.knowing(session, |entry| {
            if entry.known.working_since.take().is_some() {
                entry.lists_unwritten = true;
            }
        });
        self.keep_progress(session);
    }

    /// `session_changed` for progress: at once, or when the pace allows the next one.
    fn tell_progress(&self, id: &str) {
        let pace = self.cfg.progress_interval;
        let wait = {
            let mut gate = self.progress.gate.lock().unwrap();
            let now = Instant::now();
            let wait = gate.told.get(id).and_then(|told| {
                (*told + pace)
                    .checked_duration_since(now)
                    .filter(|d| !d.is_zero())
            });
            match wait {
                None => {
                    gate.told.insert(id.to_string(), now);
                }
                Some(_) if !gate.due.insert(id.to_string()) => return,
                Some(_) => {}
            }
            wait
        };
        let Some(wait) = wait else {
            self.publish_stored(id);
            return;
        };
        let engine = self.arc();
        let id = id.to_string();
        tokio::spawn(async move {
            tokio::time::sleep(wait).await;
            {
                let mut gate = engine.progress.gate.lock().unwrap();
                if !gate.due.remove(&id) {
                    return;
                }
                gate.told.insert(id.clone(), Instant::now());
            }
            engine.publish_stored(&id);
        });
    }

    /// Tells of a session as it is stored now, for what changed beside it. A copy that was read
    /// earlier could take back a state that the agent has since left.
    pub(super) fn publish_stored(&self, id: &str) {
        let _guard = self.session_lock.lock().unwrap();
        if let Ok(session) = self.session(id) {
            self.emit_session(&session);
        }
    }

    /// Stores when the last hook event came, without telling the apps.
    pub(super) fn note_event_quietly(&self, id: &str, now: DateTime<Utc>) {
        let _guard = self.session_lock.lock().unwrap();
        if let Ok(mut session) = self.session(id) {
            session.last_event_at = Some(now);
            let _ = self.store.upsert_session(&session);
        }
    }

    /// `Session.progress`: of an agent that has not ended.
    pub(super) fn progress_shown(&self, session: &Session) -> Option<Progress> {
        if !super::runs::is_live(session.state) {
            return None;
        }
        let mut shown = self.knowing(&session.id, |entry| {
            (entry.known != Known::default()).then(|| entry.known.shown())
        })?;
        // It does not work while it waits for the owner's next message.
        if matches!(
            session.waiting_reason,
            Some(WaitingReason::Question | WaitingReason::Interrupted)
        ) && session.state == SessionState::WaitingOnMe
        {
            shown.working_since = None;
        }
        Some(shown)
    }

    /// The step lists and the last action of an agent, ended or not.
    pub(super) fn progress_known(&self, id: &str) -> SessionProgress {
        self.knowing(id, |entry| entry.known.whole())
    }

    pub(super) fn sessions_progress(&self, id: &str) -> ApiResult {
        self.session(id)?;
        to_value(&self.knowing(id, |entry| entry.known.whole()))
    }
}
