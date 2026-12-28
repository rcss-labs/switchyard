//! Claude Code: `<session>.jsonl` is the agent's log, `<session>/subagents/` has one log and one
//! description for every subagent. Lines of other types and lines that cannot be read are skipped.

use super::*;
use serde::Deserialize;
use std::path::PathBuf;
use std::time::SystemTime;

/// Claude writes the end of a subagent just after its last line, not before.
const SLACK: chrono::Duration = chrono::Duration::seconds(2);
const NOTIFICATION: &str = "<task-notification>";

#[derive(Default)]
pub(super) struct Logs {
    /// The log of each conversation that is there, by its id.
    mains: Vec<(String, PathBuf, Agent)>,
    subagents: HashMap<String, Subagent>,
    commands: HashMap<String, Command>,
    /// How a command or subagent ended, by its id; the latest word counts.
    ends: HashMap<String, (DateTime<Utc>, WorkerState)>,
    /// When a finished subagent was told to continue.
    resumed: HashMap<String, DateTime<Utc>>,
    lines: u64,
    understood: bool,
}

#[derive(Default)]
struct Agent {
    offset: u64,
    says: Activity,
    tail: Tail,
    /// Shell calls without a result yet, by the id of the tool use.
    calls: HashMap<String, Call>,
}

/// What the last line of a log leaves open.
#[derive(Default, Clone, Copy, PartialEq)]
enum Tail {
    #[default]
    Open,
    Answered,
    Failed,
    Interrupted,
}

struct Call {
    description: Option<String>,
    command: String,
    at: Option<DateTime<Utc>>,
}

struct Command {
    parent: String,
    title: String,
    command: String,
    started: Option<DateTime<Utc>>,
}

#[derive(Default)]
struct Subagent {
    log: Agent,
    meta: Meta,
    meta_written: Option<DateTime<Utc>>,
    meta_seen: Option<SystemTime>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Meta {
    description: Option<String>,
    agent_type: Option<String>,
    model: Option<String>,
    parent_agent_id: Option<String>,
    finished: bool,
    stopped_by_user: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", default)]
#[derive(Default)]
struct Line {
    #[serde(rename = "type")]
    kind: Option<String>,
    timestamp: Option<String>,
    is_sidechain: bool,
    is_meta: bool,
    is_api_error_message: bool,
    message: Option<Message>,
    tool_use_result: Value,
    /// Of a queued message.
    content: Value,
    attachment: Value,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Message {
    model: Option<String>,
    stop_reason: Option<String>,
    content: Value,
}

impl Logs {
    pub(super) fn read(&mut self, claude_home: &Path, ask: &WorkersAsk) -> Result<(), Failed> {
        // An older record names no conversation: its one has the session's id.
        let ids = std::iter::once(&ask.id).filter(|id| !ask.conversations.contains(id));
        for id in ids.chain(&ask.conversations) {
            if self.mains.iter().any(|(known, ..)| known == id) {
                continue;
            }
            let projects = claude_home.join("projects");
            if let Some(file) = crate::usage::find_transcript(&projects, id) {
                self.mains.push((id.clone(), file, Agent::default()));
            }
        }
        let mut mains = std::mem::take(&mut self.mains);
        // A log of before that is gone takes nothing else with it.
        let current = ask.conversations.last().unwrap_or(&ask.id);
        mains.retain(|(id, file, _)| id == current || file.exists());
        let read = mains
            .iter_mut()
            .try_for_each(|(_, file, agent)| self.read_conversation(file, agent));
        self.mains = mains;
        read
    }

    fn read_conversation(&mut self, main_file: &Path, agent: &mut Agent) -> Result<(), Failed> {
        if std::fs::File::open(main_file).is_err() {
            return Err(Failed::Unknown);
        }
        self.read_log(main_file, MAIN, agent)?;
        if self.lines > 0 && !self.understood {
            return Err(Failed::Unknown);
        }

        let folder = main_file.with_extension("").join("subagents");
        for entry in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
            let name = entry.file_name();
            let Some(name) = name.to_str().and_then(|n| n.strip_prefix("agent-")) else {
                continue;
            };
            let (id, is_meta) = match (name.strip_suffix(".meta.json"), name.strip_suffix(".jsonl"))
            {
                (Some(id), _) => (id, true),
                (_, Some(id)) => (id, false),
                _ => continue,
            };
            if is_meta {
                let sub = self.subagents.entry(id.to_string()).or_default();
                sub.read_meta(&entry.path());
            } else {
                let mut sub = self.subagents.remove(id).unwrap_or_default();
                let read = self.read_log(&entry.path(), id, &mut sub.log);
                self.subagents.insert(id.to_string(), sub);
                read?;
            }
        }
        Ok(())
    }

    fn read_log(&mut self, path: &Path, id: &str, agent: &mut Agent) -> Result<(), Replaced> {
        let mut offset = agent.offset;
        let read = read_new(path, &mut offset, |bytes| {
            let line: Option<Line> = serde_json::from_slice(bytes).ok();
            if id == MAIN {
                self.lines += 1;
            }
            let Some(line) = line.filter(|l| l.kind.is_some()) else {
                return;
            };
            self.understood = true;
            // Earlier versions kept the lines of subagents in the agent's log.
            if id != MAIN || !line.is_sidechain {
                self.take(id, agent, line);
            }
        });
        agent.offset = offset;
        read
    }

    fn take(&mut self, id: &str, agent: &mut Agent, line: Line) {
        let at = time_of(line.timestamp.as_deref());
        agent.says.started = agent.says.started.or(at);
        match line.kind.as_deref() {
            Some("queue-operation") => self.notified(line.content.as_str(), at),
            Some("attachment") => self.notified(line.attachment["prompt"].as_str(), at),
            Some(kind @ ("user" | "assistant")) => {
                let Some(message) = line.message else { return };
                if !line.is_meta {
                    agent.says.last = at.or(agent.says.last);
                }
                if kind == "assistant" {
                    if let Some(model) = message.model.filter(|m| !m.starts_with('<')) {
                        agent.says.model = Some(model);
                    }
                    agent.tail = match message.stop_reason.as_deref() {
                        _ if line.is_api_error_message => Tail::Failed,
                        Some("end_turn" | "stop_sequence") => Tail::Answered,
                        _ => Tail::Open,
                    };
                    for block in message.content.as_array().into_iter().flatten() {
                        self.assistant_block(agent, block, at);
                    }
                    return;
                }
                let texts: Vec<&str> = match &message.content {
                    Value::String(text) => vec![text],
                    Value::Array(blocks) => {
                        blocks.iter().filter_map(|b| b["text"].as_str()).collect()
                    }
                    _ => Vec::new(),
                };
                for text in &texts {
                    self.notified(Some(text), at);
                }
                if line.is_meta {
                    return;
                }
                let interrupted = texts
                    .iter()
                    .any(|t| t.starts_with("[Request interrupted by user"));
                agent.tail = if interrupted {
                    Tail::Interrupted
                } else {
                    Tail::Open
                };
                // What the CLI itself puts there starts with a tag or a bracket.
                if let Some(text) = texts.first() {
                    let owners = !text.starts_with('<') && !interrupted;
                    if id != MAIN || owners {
                        agent.says.asked(text);
                    }
                }
                for block in message.content.as_array().into_iter().flatten() {
                    if let Some(tool) = block["tool_use_id"].as_str() {
                        self.result(id, agent, tool, &line.tool_use_result, at);
                    }
                }
            }
            _ => {}
        }
    }

    fn assistant_block(&mut self, agent: &mut Agent, block: &Value, at: Option<DateTime<Utc>>) {
        match block["type"].as_str() {
            Some("text") => agent
                .says
                .step(at, block["text"].as_str().unwrap_or_default()),
            Some("tool_use") => {
                let name = block["name"].as_str().unwrap_or("tool");
                let input = &block["input"];
                agent.says.step(at, &tool_step(name, input));
                if let (Some(tool), Some(command)) =
                    (block["id"].as_str(), input["command"].as_str())
                {
                    let call = Call {
                        description: input["description"].as_str().map(str::to_string),
                        command: cut(command, TASK),
                        at,
                    };
                    agent.calls.insert(tool.to_string(), call);
                }
            }
            _ => {}
        }
    }

    /// The result of a tool: a command that went to the background, the end of a task, or a
    /// subagent that was told to continue.
    fn result(
        &mut self,
        id: &str,
        agent: &mut Agent,
        tool: &str,
        result: &Value,
        at: Option<DateTime<Utc>>,
    ) {
        let call = agent.calls.remove(tool);
        if let (Some(task), Some(call)) = (result["backgroundTaskId"].as_str(), call) {
            let title = call.description.as_deref().unwrap_or(&call.command);
            let command = Command {
                parent: id.to_string(),
                title: one_line(title, TITLE),
                command: call.command,
                started: call.at.or(at),
            };
            self.commands.insert(task.to_string(), command);
        }
        if let (Some(task), true) = (result["task_id"].as_str(), result["task_type"].is_string()) {
            self.ended(task, at, WorkerState::Stopped);
        }
        if let Some(sub) = result["agentId"].as_str() {
            if result["status"] == "completed" {
                self.ended(sub, at, WorkerState::Done);
            }
        }
        if let (Some(sub), Some(at)) = (result["resumedAgentId"].as_str(), at) {
            self.resumed.insert(sub.to_string(), at);
        }
    }

    fn ended(&mut self, id: &str, at: Option<DateTime<Utc>>, state: WorkerState) {
        let Some(at) = at else { return };
        if self.ends.get(id).is_none_or(|(before, _)| *before <= at) {
            self.ends.insert(id.to_string(), (at, state));
        }
    }

    /// The CLI's word that a background task is over.
    fn notified(&mut self, text: Option<&str>, at: Option<DateTime<Utc>>) {
        let Some(text) = text.filter(|t| t.trim_start().starts_with(NOTIFICATION)) else {
            return;
        };
        // Only the head: the summary after it can say anything.
        let head = text.split("<summary>").next().unwrap_or_default();
        let tag = |name: &str| {
            let (_, rest) = head.split_once(&format!("<{name}>"))?;
            Some(rest.split_once(&format!("</{name}>"))?.0.trim())
        };
        let state = match tag("status") {
            Some("completed") => WorkerState::Done,
            Some("failed") => WorkerState::Failed,
            Some("killed" | "stopped") => WorkerState::Stopped,
            _ => return,
        };
        if let Some(task) = tag("task-id") {
            self.ended(task, at, state);
        }
    }

    /// State and end of a subagent. Each sign of an end counts only if nothing was written after
    /// it: a finished subagent can be told to continue.
    fn subagent_state(
        &self,
        ask: &WorkersAsk,
        id: &str,
        sub: &Subagent,
    ) -> (WorkerState, Option<DateTime<Utc>>) {
        let written = sub.log.says.last;
        let last = written.max(self.resumed.get(id).copied());
        let holds = |end: DateTime<Utc>| last.is_none_or(|last| last <= end + SLACK);
        if let Some((at, state)) = self.ends.get(id).filter(|(at, _)| holds(*at)) {
            return (*state, Some(*at));
        }
        if sub.meta_written.is_some_and(holds) {
            if sub.meta.stopped_by_user {
                return (WorkerState::Stopped, written);
            }
            if sub.meta.finished {
                return (WorkerState::Done, written);
            }
        }
        if written.is_some_and(holds) {
            match sub.log.tail {
                Tail::Answered => return (WorkerState::Done, written),
                Tail::Failed => return (WorkerState::Failed, written),
                Tail::Interrupted => return (WorkerState::Stopped, written),
                Tail::Open => {}
            }
        }
        match unfinished(ask, last) {
            WorkerState::Running => (WorkerState::Running, None),
            state => (state, written),
        }
    }

    /// The log of the current conversation, else the newest one that is there.
    fn main_of(&self, ask: &WorkersAsk) -> Option<&Agent> {
        let current = ask.conversations.last().unwrap_or(&ask.id);
        let found = self.mains.iter().find(|(id, ..)| id == current);
        found.or(self.mains.last()).map(|(.., main)| main)
    }

    pub(super) fn workers(&self, ask: &WorkersAsk) -> Vec<Worker> {
        let mut workers = vec![match self.main_of(ask) {
            Some(main) => main.says.main(ask),
            None => Activity::default().main(ask),
        }];
        for (id, sub) in &self.subagents {
            let (state, ended_at) = self.subagent_state(ask, id, sub);
            let says = &sub.log.says;
            let title = sub.meta.description.as_deref().or(says.task.as_deref());
            workers.push(Worker {
                id: id.clone(),
                parent: sub.meta.parent_agent_id.clone(),
                kind: WorkerKind::Subagent,
                title: one_line(title.unwrap_or("subagent"), TITLE),
                role: sub.meta.agent_type.clone(),
                model: says.model.clone().or_else(|| sub.meta.model.clone()),
                state,
                started_at: says.started.or(sub.meta_written),
                ended_at,
                activity: (state == WorkerState::Running)
                    .then(|| says.newest())
                    .flatten(),
            });
        }
        for (id, command) in &self.commands {
            let (state, ended_at) = match self.ends.get(id) {
                Some((at, state)) => (*state, Some(*at)),
                None => (unfinished(ask, command.started), None),
            };
            workers.push(Worker {
                id: id.clone(),
                parent: Some(command.parent.clone()),
                kind: WorkerKind::Command,
                title: command.title.clone(),
                role: None,
                model: None,
                state,
                started_at: command.started,
                ended_at,
                activity: None,
            });
        }
        workers
    }

    pub(super) fn detail(&self, ask: &WorkersAsk, worker: &str) -> WorkerDetail {
        if worker == MAIN {
            let main = self.main_of(ask);
            return main.map(|main| main.says.detail()).unwrap_or_default();
        }
        if let Some(sub) = self.subagents.get(worker) {
            return sub.log.says.detail();
        }
        let command = self.commands.get(worker);
        WorkerDetail {
            task: command.map(|c| c.command.clone()),
            steps: Vec::new(),
        }
    }
}

impl Subagent {
    /// Read again when it was written again; one that is half written is read next time.
    fn read_meta(&mut self, path: &Path) {
        let Ok(written) = std::fs::metadata(path).and_then(|m| m.modified()) else {
            return;
        };
        if self.meta_seen == Some(written) {
            return;
        }
        let meta = std::fs::read(path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok());
        if let Some(meta) = meta {
            self.meta = meta;
            self.meta_seen = Some(written);
            self.meta_written = Some(written.into());
        }
    }
}
