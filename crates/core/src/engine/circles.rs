//! "This agent seems to go in circles": the same error again and again, or a long time without a
//! change in its folder. Core only tells the owner; nothing is typed, stopped or delayed, and the
//! hook that reports a call is not kept waiting for git.

use super::questions::agent_of;
use super::*;
use chrono::TimeDelta;
use ring::digest::{digest, SHA256};
use std::collections::{HashMap, VecDeque};
use switchyard_proto::{
    CircleKind, CircleTries, CircleTry, Circles, HookEvent, NoticeKind, TerminalStatus,
};

/// The same error this often, the first and the last this far apart.
const SAME_ERROR_TRIES: u32 = 4;
const SAME_ERROR_SPAN: TimeDelta = TimeDelta::minutes(10);
/// A turn this long with this many calls and no change.
const NO_CHANGE_SPAN: TimeDelta = TimeDelta::minutes(30);
const NO_CHANGE_CALLS: u32 = 30;
/// The folder is looked at no more often than this.
const BETWEEN_LOOKS: TimeDelta = TimeDelta::seconds(60);
/// After this many failures of git in a row the folder is left alone until the next turn.
const GIVE_UP: u8 = 3;
const KEPT_ERRORS: usize = 50;
const KEPT_TRIES: usize = 20;
/// Only the end of an output is read.
const OUTPUT_TAIL: usize = 4096;
const SHOWN: usize = 300;
/// The part of the error line that makes the mark.
const MARKED: usize = 200;

/// The tools after whose call a file can be another one.
pub(super) const WRITES: &[&str] = &[
    "Bash",
    "Edit",
    "Write",
    "MultiEdit",
    "NotebookEdit",
    "apply_patch",
    "shell",
    "exec_command",
];

/// The tools that keep the list of steps: neither work on the task nor a try at it.
const BOOKKEEPING: &[&str] = &[
    "TaskCreate",
    "TaskUpdate",
    "TaskList",
    "TaskGet",
    "TodoWrite",
    "update_plan",
    "ToolSearch",
];

/// One error of one agent or subagent.
struct Repeated {
    mark: String,
    count: u32,
    first: DateTime<Utc>,
}

#[derive(Default)]
struct Watch {
    /// Counts the turns, so that a late look of the folder is not taken for this one's.
    turn: u64,
    /// The start of the turn, or the last change.
    since: Option<DateTime<Utc>>,
    calls: u32,
    errors: VecDeque<Repeated>,
    /// With the mark of each try.
    tries: VecDeque<(String, CircleTry)>,
    /// The folder's mark at the last look.
    folder: Option<String>,
    looked_at: Option<DateTime<Utc>>,
    /// A call that can write came since the last look.
    wrote: bool,
    failed_looks: u8,
    /// A change was seen since the last failed call.
    changed: bool,
    sign: Option<(String, Circles)>,
    noticed: bool,
}

impl Watch {
    fn new_turn(&mut self, now: Option<DateTime<Utc>>) {
        *self = Watch {
            turn: self.turn + 1,
            since: now,
            ..Watch::default()
        };
    }

    /// A file changed: what was counted until now is over.
    fn moved_on(&mut self, now: DateTime<Utc>) {
        self.since = Some(now);
        self.calls = 0;
        self.changed = true;
        self.sign = None;
        self.errors.clear();
    }

    fn failed(&mut self, mark: String, command: String, error: String, now: DateTime<Utc>) {
        let known = self.errors.iter().position(|e| e.mark == mark);
        let mut entry = match known.and_then(|at| self.errors.remove(at)) {
            Some(entry) => entry,
            None => Repeated {
                mark: mark.clone(),
                count: 0,
                first: now,
            },
        };
        entry.count += 1;
        let changed = std::mem::take(&mut self.changed);
        let changed_before = self.folder.is_some().then_some(changed);
        self.tries.push_back((
            mark.clone(),
            CircleTry {
                at: now,
                command,
                error,
                changed_before,
            },
        ));
        if self.tries.len() > KEPT_TRIES {
            self.tries.pop_front();
        }
        self.errors.push_back(entry);
        if self.errors.len() > KEPT_ERRORS {
            self.errors.pop_front();
        }
    }

    /// The sign that holds now, if one newly does.
    fn judge(&mut self, now: DateTime<Utc>) -> Option<&Circles> {
        // The newest error is the one the agent is at.
        let repeated = self
            .errors
            .back()
            .filter(|e| e.count >= SAME_ERROR_TRIES && now - e.first >= SAME_ERROR_SPAN);
        let known_folder = self.folder.is_some();
        let found = if let Some(e) = repeated {
            let last = self.tries.iter().rev().find(|(m, _)| *m == e.mark);
            last.map(|(_, last)| {
                let circles = Circles {
                    since: e.first,
                    kind: CircleKind::SameError,
                    tries: e.count,
                    calls: None,
                    sample: Some(last.error.clone()),
                    command: Some(last.command.clone()),
                    changed_after_try: known_folder.then_some(1),
                };
                (e.mark.clone(), circles)
            })
        } else {
            let long = self
                .since
                .is_some_and(|since| now - since >= NO_CHANGE_SPAN);
            // A write that was not looked at yet may have changed something.
            (long && self.calls >= NO_CHANGE_CALLS && known_folder && !self.wrote).then(|| {
                let circles = Circles {
                    since: self.since.unwrap_or(now),
                    kind: CircleKind::NoChange,
                    tries: 0,
                    calls: Some(self.calls),
                    sample: None,
                    command: None,
                    changed_after_try: None,
                };
                (String::new(), circles)
            })
        };
        let new = found.is_some() && self.sign.is_none();
        if found.is_some() {
            self.sign = found;
        }
        self.sign.as_ref().filter(|_| new).map(|(_, c)| c)
    }
}

#[derive(Default)]
pub(super) struct Watcher {
    agents: Mutex<HashMap<String, Watch>>,
    /// One look at a folder at a time, so that they are taken in the order they were asked for.
    looking: Arc<tokio::sync::Mutex<()>>,
}

fn quiet_file(data_dir: &std::path::Path, id: &str) -> Option<PathBuf> {
    Some(switchyard_runner::ops::session_dir(data_dir, id)?.join("quiet.json"))
}

fn cut(text: &str, limit: usize) -> String {
    text.chars().take(limit).collect()
}

/// An error line without what differs from run to run.
fn normalized(line: &str) -> String {
    let word = |word: &str| -> String {
        if ["/tmp/", "/var/folders/"].iter().any(|t| word.contains(t)) {
            return "<tmp>".into();
        }
        let mut out = String::new();
        let mut rest = word;
        while !rest.is_empty() {
            let length = rest
                .find(|c: char| !c.is_ascii_alphanumeric())
                .unwrap_or(rest.len());
            if length == 0 {
                let c = rest.chars().next().unwrap_or(' ');
                out.push(c);
                rest = &rest[c.len_utf8()..];
                continue;
            }
            let (run, after) = rest.split_at(length);
            rest = after;
            let digits = run.bytes().any(|b| b.is_ascii_digit());
            let hex = |s: &str| s.bytes().all(|b| b.is_ascii_hexdigit());
            if digits && (run.strip_prefix("0x").is_some_and(hex) || run.len() >= 6 && hex(run)) {
                out.push('#');
                continue;
            }
            let mut number = false;
            for c in run.chars() {
                if !c.is_ascii_digit() {
                    out.push(c);
                } else if !number {
                    out.push('#');
                }
                number = c.is_ascii_digit();
            }
        }
        out
    };
    let words: Vec<String> = line.split_whitespace().map(word).collect();
    cut(&words.join(" "), MARKED)
}

fn one_spaced(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The whole of what a tool was asked to do, so that different calls are told apart. What the
/// agent says about a command is not a part of it.
fn asked(input: &Value) -> String {
    let mut input = input.clone();
    if let Some(command) = input["command"].as_str().map(one_spaced) {
        input["command"] = Value::String(command);
        if let Some(fields) = input.as_object_mut() {
            fields.remove("description");
        }
    }
    let whole = digest(&SHA256, input.to_string().as_bytes());
    whole.as_ref().iter().map(|b| format!("{b:02x}")).collect()
}

/// The command and the error line of a failed call, as shown, and the mark of the two.
fn failure(payload: &Value) -> Option<(String, String, String)> {
    let tool = payload.get("tool_name")?.as_str()?;
    if payload["is_interrupt"].as_bool() == Some(true) {
        return None;
    }
    let input = &payload["tool_input"];
    let command = ["command", "file_path"]
        .iter()
        .find_map(|key| input[*key].as_str())
        .unwrap_or_default();
    let command = command.lines().next().unwrap_or_default();
    let command = one_spaced(command);
    let output = payload["error"].as_str()?;
    let mut from = output.len().saturating_sub(OUTPUT_TAIL);
    while !output.is_char_boundary(from) {
        from += 1;
    }
    let line = output[from..]
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty())?;
    let agent = agent_of(payload).unwrap_or_default();
    let mark = [&agent, tool, &asked(input), &normalized(line)].join("\0");
    let shown = match command.is_empty() {
        true => tool.to_string(),
        false => cut(&command, SHOWN),
    };
    Some((mark, shown, cut(line.trim(), SHOWN)))
}

impl Engine {
    /// What one hook event of an agent says about circles.
    pub(super) fn watch_circles(&self, session: &Session, event: &HookEvent) {
        let id = session.id.as_str();
        let now = self.now();
        let of_main = agent_of(&event.payload).is_none();
        match event.event.as_str() {
            "UserPromptSubmit" | "Stop" | "StopFailure" | "Interrupt" | "SessionEnd" if of_main => {
                let starts = event.event == "UserPromptSubmit" && !self.circles_quiet(id);
                let had = {
                    let mut agents = self.circles.agents.lock().unwrap();
                    let watch = agents.entry(id.to_string()).or_default();
                    let had = watch.sign.is_some();
                    watch.new_turn(starts.then_some(now));
                    watch.looked_at = starts.then_some(now);
                    had
                };
                if had {
                    self.show_circles(id);
                }
                if starts {
                    self.look_at_folder(session);
                }
            }
            "PostToolUse" | "PostToolUseFailure"
                if !BOOKKEEPING.iter().any(|t| event.payload["tool_name"] == *t)
                    && !self.circles_quiet(id) =>
            {
                let failed = (event.event == "PostToolUseFailure")
                    .then(|| failure(&event.payload))
                    .flatten();
                let tool = event.payload["tool_name"].as_str().unwrap_or_default();
                let look = {
                    let mut agents = self.circles.agents.lock().unwrap();
                    let watch = agents.entry(id.to_string()).or_default();
                    // Core was started during this turn.
                    watch.since.get_or_insert(now);
                    watch.calls += 1;
                    watch.wrote |= WRITES.contains(&tool);
                    if let Some((mark, command, error)) = failed {
                        watch.failed(mark, command, error, now);
                    }
                    let due = watch.looked_at.is_none_or(|at| now - at >= BETWEEN_LOOKS);
                    let look = due
                        && watch.failed_looks < GIVE_UP
                        && (watch.wrote || watch.folder.is_none());
                    if look {
                        watch.looked_at = Some(now);
                    }
                    look
                };
                match look {
                    true => self.look_at_folder(session),
                    false => self.judge_circles(id),
                }
            }
            _ => {}
        }
    }

    /// Takes the folder's mark beside the hook, and then judges.
    fn look_at_folder(&self, session: &Session) {
        let engine = self.arc();
        let (id, host, path) = (
            session.id.clone(),
            session.host.clone(),
            session.path.clone(),
        );
        let turn = self
            .circles
            .agents
            .lock()
            .unwrap()
            .get(&id)
            .map(|watch| watch.turn);
        tokio::spawn(async move {
            let _one = engine.circles.looking.lock().await;
            let Ok(workspace) = engine.workspace(&host) else {
                return;
            };
            let found = workspace.folder_mark(&path).await;
            let moved = {
                let mut agents = engine.circles.agents.lock().unwrap();
                let Some(watch) = agents.get_mut(&id).filter(|w| Some(w.turn) == turn) else {
                    return;
                };
                match found {
                    Ok(mark) => {
                        watch.failed_looks = 0;
                        watch.wrote = false;
                        let changed = watch.folder.is_some() && watch.folder != mark;
                        watch.folder = mark;
                        let had = watch.sign.is_some();
                        if changed {
                            watch.moved_on(engine.now());
                        }
                        changed && had
                    }
                    Err(_) => {
                        watch.failed_looks += 1;
                        false
                    }
                }
            };
            match moved {
                true => engine.show_circles(&id),
                false => engine.judge_circles(&id),
            }
        });
    }

    fn judge_circles(&self, id: &str) {
        let now = self.now();
        let said = {
            let mut agents = self.circles.agents.lock().unwrap();
            let Some(watch) = agents.get_mut(id) else {
                return;
            };
            let Some(circles) = watch.judge(now).cloned() else {
                return;
            };
            let first = !std::mem::replace(&mut watch.noticed, true);
            first.then_some(circles)
        };
        self.show_circles(id);
        let Some(circles) = said.filter(|_| self.settings().notice_circles) else {
            return;
        };
        let body = match circles.calls {
            None => format!(
                "The same command failed {} times with the same error.",
                circles.tries
            ),
            Some(calls) => format!(
                "It has worked for {} minutes and {calls} steps, and no file changed.",
                (now - circles.since).num_minutes()
            ),
        };
        if let Ok(session) = self.session(id) {
            self.notice(
                NoticeKind::AgentInCircles,
                &session,
                "seems to go in circles",
                &body,
            );
        }
    }

    /// Tells the apps the session with what is known now.
    fn show_circles(&self, id: &str) {
        let _ = self.update_session(id, |_| true);
    }

    fn circles_quiet(&self, id: &str) -> bool {
        quiet_file(&self.cfg.data_dir, id).is_some_and(|file| file.exists())
    }

    /// `Session.circles` and `Session.circles_quiet`: kept beside the database, not in it.
    pub(super) fn show_circles_on(&self, session: &mut Session) {
        session.circles_quiet = self.circles_quiet(&session.id);
        let working = !is_over(session.state)
            && !matches!(session.terminal, TerminalStatus::None if session.ended_at.is_some());
        session.circles = self
            .circles
            .agents
            .lock()
            .unwrap()
            .get(&session.id)
            .and_then(|watch| watch.sign.as_ref())
            .filter(|_| working)
            .map(|(_, circles)| circles.clone());
    }

    pub(super) fn sessions_circles(&self, id: &str) -> ApiResult {
        self.session(id)?;
        let agents = self.circles.agents.lock().unwrap();
        let tries = agents.get(id).map(|watch| {
            // With a sign of one error, its tries; else what failed lately.
            let of_sign = watch.sign.as_ref().map(|(mark, _)| mark.as_str());
            let of_sign = of_sign.filter(|mark| !mark.is_empty());
            watch
                .tries
                .iter()
                .filter(|(mark, _)| of_sign.is_none_or(|of| of == mark))
                .map(|(_, t)| t.clone())
                .collect()
        });
        to_value(&CircleTries {
            tries: tries.unwrap_or_default(),
        })
    }

    pub(super) fn sessions_circles_quiet(&self, id: &str, quiet: bool) -> ApiResult {
        self.session(id)?;
        let file = quiet_file(&self.cfg.data_dir, id).ok_or_else(|| invalid("bad session id"))?;
        if quiet {
            std::fs::create_dir_all(file.parent().unwrap_or(&self.cfg.data_dir))
                .and_then(|()| std::fs::write(&file, b"{\"quiet\":true}"))
                .map_err(internal)?;
            self.circles.agents.lock().unwrap().remove(id);
        } else if file.exists() {
            std::fs::remove_file(&file).map_err(internal)?;
        }
        let session = self.update_session(id, |_| true)?;
        to_value(&self.shown(session))
    }

    pub(super) fn forget_circles(&self, id: &str) {
        self.circles.agents.lock().unwrap().remove(id);
    }
}
