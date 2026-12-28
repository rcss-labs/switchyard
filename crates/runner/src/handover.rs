//! Handing an agent's conversation to another engine: what is read of each engine's
//! conversation, and the history file written beside the agent's work.

use crate::ops::{exited_within, session_dir, uuid_like, OpError, OpResult};
use crate::programs::ProgramFinder;
use crate::usage;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, BufWriter};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};
use switchyard_conversation::history::{Part, Writer};
use switchyard_conversation::{Entry, Who, TAKES_OVER, UNREADABLE_LINE};
use switchyard_proto::{kinds, AgentKind};
use switchyard_workspace::git::Git;

/// One engine whose conversations are asked for, the earlier ones first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EngineAsk {
    pub agent: AgentKind,
    pub conversations: Vec<String>,
    /// Only fills `since_first`: the conversations are always read whole.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<DateTime<Utc>>,
}

/// The history file that was written, and the parts of it that the first message quotes.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HandoverWritten {
    pub path: String,
    /// How many entries the file has.
    pub count: u32,
    /// What could not be read, in sentences for the owner.
    #[serde(default)]
    pub gaps: Vec<String>,
    /// The first message of the owner.
    #[serde(default)]
    pub first: Option<Numbered>,
    /// The newest entries, oldest first.
    #[serde(default)]
    pub latest: Vec<Numbered>,
    /// The number of the first entry after `EngineAsk::since`.
    #[serde(default)]
    pub since_first: Option<u32>,
}

/// An entry with its number in the history file. `cut`: the text here is not all of it.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Numbered {
    pub n: u32,
    pub who: Who,
    pub agent: AgentKind,
    pub text: String,
    #[serde(default)]
    pub cut: bool,
}

/// A page of one engine's conversations. `from` is the place of the first entry, from 0.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConversationPage {
    pub entries: Vec<PagedEntry>,
    pub from: u32,
    pub total: u32,
    /// What could not be read, as in `HandoverWritten`.
    #[serde(default)]
    pub gaps: Vec<String>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PagedEntry {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<DateTime<Utc>>,
    pub who: Who,
    pub text: String,
    #[serde(default)]
    pub cut: bool,
}

/// Where the conversations are on this computer.
pub(crate) struct Sources<'a> {
    pub home: &'a Path,
    pub data_dir: &'a Path,
    pub yard: &'a Path,
    pub programs: &'a ProgramFinder,
    pub opencode: Option<String>,
    pub opencode_limit: Duration,
}

/// `latest` holds at most this much text, and each of its entries and `first` at most `QUOTE_BYTES`.
const LATEST_BYTES: usize = 64 * 1024;
const QUOTE_BYTES: usize = 8 * 1024;
/// Of a quoted output its first and its last part of this size.
const OUTPUT_END_BYTES: usize = 1024;
const PAGE_TEXT_BYTES: usize = 64 * 1024;
/// The answer is one line of the link, which holds 1 MB at most.
const PAGE_BYTES: usize = 768 * 1024;
const CUT_MARK: &str = "\n[…]\n";
/// What `yard` gets to stop OpenCode's server in, once it is asked to end.
const STOP_GRACE: Duration = Duration::from_secs(6);
/// The exit code of `yard conversation` for a session OpenCode does not have.
const UNKNOWN_SESSION: i32 = 4;
/// What stands in the history for a message by which an earlier switch handed the work over.
const HANDED_OVER: &str = "a message of Switchyard that handed the work over";

/// What one engine's conversations hold.
struct Conversations {
    agent: AgentKind,
    entries: Vec<Entry>,
    gaps: Vec<String>,
}

#[derive(Clone, Copy)]
enum Failure {
    NotFound,
    Unread,
}

impl Sources<'_> {
    pub fn write(
        &self,
        git: &Git,
        session_id: &str,
        folder: &str,
        title: &str,
        engines: &[EngineAsk],
    ) -> OpResult<HandoverWritten> {
        self.check_session(session_id)?;
        let folder = Path::new(folder);
        if !folder.is_absolute() || !folder.is_dir() {
            return Err(OpError("not a folder".into()));
        }
        let state = folder.join(".switchyard");
        if std::fs::symlink_metadata(&state).is_ok_and(|m| m.is_symlink()) {
            return Err(OpError(format!("{} is a link", state.display())));
        }
        git.ignore_state_dir_in_work_tree(folder)?;

        let read: Vec<Conversations> = engines
            .iter()
            .map(|engine| self.read(session_id, engine, folder))
            .collect();
        let order = in_order(&read);

        // Where the engine that comes back was paused: nothing after it, no mark.
        let paused = engines
            .iter()
            .filter_map(|engine| Some((engine.since?, engine.agent)))
            .min_by_key(|(since, _)| *since);
        let mark = paused.and_then(|(since, agent)| {
            let after = |&(engine, entry): &(usize, usize)| {
                read[engine].entries[entry].at.is_some_and(|at| at > since)
            };
            let place = order.iter().position(after)?;
            Some((place, agent))
        });

        std::fs::create_dir_all(&state)?;
        let path = state.join(format!("handover-{session_id}.md"));
        let beside = state.join(format!(".tmp-{}", uuid_like()));
        let count = write_history(&beside, title, &read, &order, mark)
            .and_then(|count| std::fs::rename(&beside, &path).map(|()| count));
        let count = count.inspect_err(|_| {
            let _ = std::fs::remove_file(&beside);
        })?;

        let numbered = |at: usize| {
            let (engine, entry) = order[at];
            let entry = &read[engine].entries[entry];
            let (text, cut) = quote(entry);
            Numbered {
                n: at as u32 + 1,
                who: entry.who,
                agent: read[engine].agent,
                text,
                cut,
            }
        };
        let entry_at = |&(engine, entry): &(usize, usize)| &read[engine].entries[entry];
        let first = order.iter().position(|at| entry_at(at).who == Who::Owner);
        let mut latest = Vec::new();
        let mut bytes = 0;
        for at in (0..order.len()).rev() {
            let entry = numbered(at);
            bytes += entry.text.len();
            if bytes > LATEST_BYTES {
                break;
            }
            latest.push(entry);
        }
        latest.reverse();

        Ok(HandoverWritten {
            path: path.display().to_string(),
            count,
            first: first.map(numbered),
            latest,
            since_first: mark.map(|(place, _)| place as u32 + 1),
            gaps: read.into_iter().flat_map(|engine| engine.gaps).collect(),
        })
    }

    pub fn page(
        &self,
        session_id: &str,
        engine: &EngineAsk,
        from: Option<u32>,
        count: u32,
    ) -> OpResult<ConversationPage> {
        self.check_session(session_id)?;
        let read = self.read(session_id, engine, self.home);
        let total = read.entries.len();
        let count = count as usize;
        let start = match from {
            Some(from) => total.min(from as usize),
            None => total.saturating_sub(count),
        };
        let end = total.min(start.saturating_add(count));
        let paged = |entry: &Entry| {
            let (text, cut) = cut_to(&entry.text, PAGE_TEXT_BYTES);
            PagedEntry {
                at: entry.at,
                who: entry.who,
                text,
                cut,
            }
        };
        // What does not fit is left out at the far side of what was asked for: the newest page
        // keeps its end, a page from a place keeps its beginning.
        let mut places: Vec<usize> = (start..end).collect();
        if from.is_none() {
            places.reverse();
        }
        let mut entries = Vec::new();
        let mut bytes = 0;
        for place in places {
            let entry = paged(&read.entries[place]);
            bytes += serde_json::to_string(&entry).map_or(PAGE_BYTES, |json| json.len());
            if bytes > PAGE_BYTES {
                break;
            }
            entries.push(entry);
        }
        let first = if from.is_none() {
            entries.reverse();
            end - entries.len()
        } else {
            start
        };
        Ok(ConversationPage {
            from: first as u32,
            total: total as u32,
            entries,
            gaps: read.gaps,
        })
    }

    fn check_session(&self, session_id: &str) -> OpResult<()> {
        session_dir(self.data_dir, session_id)
            .map(drop)
            .ok_or_else(|| OpError("that is not the id of a session".into()))
    }

    /// The conversations of one engine, whole and in the order they are asked for. What cannot
    /// be read is a gap; what was read of it before that stays.
    fn read(&self, session_id: &str, ask: &EngineAsk, folder: &Path) -> Conversations {
        let name = kinds::of(ask.agent).name;
        let mut entries = Vec::new();
        let mut gaps: Vec<String> = Vec::new();
        let mut asked = HashSet::new();
        for id in ask.conversations.iter().filter(|id| asked.insert(*id)) {
            // It names a file or an argument of a program.
            let plain = !id.is_empty()
                && id
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
            let result = match ask.agent {
                _ if !plain => Err(Failure::NotFound),
                AgentKind::Opencode => self.read_opencode(id, folder, &mut entries),
                agent => self.read_files(agent, session_id, id, &mut entries),
            };
            let Err(failure) = result else {
                continue;
            };
            let what = match failure {
                Failure::NotFound => "found",
                Failure::Unread => "read",
            };
            let gap = format!("The conversation of {name} could not be {what}.");
            if !gaps.contains(&gap) {
                gaps.push(gap);
            }
        }
        for entry in &mut entries {
            if handed_over(ask.agent, entry) {
                entry.who = Who::Missing;
                entry.text = HANDED_OVER.into();
            }
        }
        let unreadable = entries
            .iter()
            .filter(|e| e.who == Who::Missing && e.text == UNREADABLE_LINE)
            .count();
        if unreadable > 0 {
            let lines = if unreadable == 1 { "line" } else { "lines" };
            gaps.push(format!(
                "{unreadable} {lines} of the conversation of {name} could not be understood."
            ));
        }
        Conversations {
            agent: ask.agent,
            entries,
            gaps,
        }
    }

    fn read_files(
        &self,
        agent: AgentKind,
        session_id: &str,
        id: &str,
        entries: &mut Vec<Entry>,
    ) -> Result<(), Failure> {
        let files = match agent {
            AgentKind::Claude => {
                let projects = self.programs.claude_home(self.home).join("projects");
                usage::find_transcript(&projects, id).into_iter().collect()
            }
            _ => {
                // The `CODEX_HOME` of an earlier version first, as `find_codex_conversation` does.
                let old = session_dir(self.data_dir, session_id).map(|d| d.join(".switchyard"));
                let mut files = old.map_or_else(Vec::new, |old| usage::rollouts_of(&old, id));
                if files.is_empty() {
                    files = usage::rollouts_of(&self.programs.codex_home(self.home), id);
                }
                files.sort_by(|a, b| a.file_name().cmp(&b.file_name()));
                files
            }
        };
        if files.is_empty() {
            return Err(Failure::NotFound);
        }
        for file in files {
            File::open(file)
                .and_then(|file| {
                    let each = &mut |entry| entries.push(entry);
                    switchyard_conversation::read(agent, BufReader::new(file), each)
                })
                .map_err(|_| Failure::Unread)?;
        }
        Ok(())
    }

    /// Runs `yard conversation` and takes its entries as they come. What it writes to stderr is
    /// not kept.
    fn read_opencode(
        &self,
        id: &str,
        folder: &Path,
        entries: &mut Vec<Entry>,
    ) -> Result<(), Failure> {
        let program = self.opencode.as_deref().unwrap_or("opencode");
        let env = if Path::new(program).is_absolute() {
            self.programs
                .environment_for(Path::new(program), Default::default())
        } else {
            self.programs.environment()
        };
        let mut command = Command::new(self.yard);
        command
            .args(["conversation", "--opencode", program, "--id", id])
            .env_clear()
            .envs(env)
            .current_dir(folder)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .process_group(0);
        switchyard_proto::process::close_inherited_fds(&mut command);
        let mut child = command.spawn().map_err(|_| Failure::Unread)?;
        let stdout = child.stdout.take().ok_or(Failure::Unread)?;
        let (send, lines) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).split(b'\n') {
                let Ok(line) = line else { break };
                if send.send(line).is_err() {
                    break;
                }
            }
        });

        let deadline = Instant::now() + self.opencode_limit;
        let mut understood = true;
        let mut take = |line: Vec<u8>| match serde_json::from_slice(&line) {
            Ok(entry) => entries.push(entry),
            Err(_) => understood = false,
        };
        let ended = loop {
            match lines.recv_timeout(Duration::from_millis(50)) {
                Ok(line) => take(line),
                Err(RecvTimeoutError::Disconnected) => {
                    let left = deadline.saturating_duration_since(Instant::now());
                    break exited_within(&child, left).unwrap_or(false);
                }
                Err(RecvTimeoutError::Timeout) => {
                    if exited_within(&child, Duration::ZERO).unwrap_or(false) {
                        break true;
                    }
                }
            }
            if Instant::now() >= deadline {
                break false;
            }
        };
        let group = child.id() as i32;
        if !ended {
            // Asked first: OpenCode's server has a group of its own, which `yard` stops.
            // SAFETY: the group of a child that is not reaped yet.
            unsafe { libc::killpg(group, libc::SIGTERM) };
            let _ = exited_within(&child, STOP_GRACE);
        }
        // SAFETY: as above: it is still not reaped.
        unsafe { libc::killpg(group, libc::SIGKILL) };
        let status = child.wait().map_err(|_| Failure::Unread)?;
        // What was still on its way.
        while let Ok(line) = lines.recv_timeout(Duration::from_millis(500)) {
            take(line);
        }
        match status.code() {
            Some(0) if ended && understood => Ok(()),
            Some(UNKNOWN_SESSION) => Err(Failure::NotFound),
            _ => Err(Failure::Unread),
        }
    }
}

/// Whether the entry is the handover of an earlier switch, which the record has as the owner's.
/// It would nest at each switch. A new OpenCode conversation has Switchyard's instructions ahead
/// of it.
fn handed_over(agent: AgentKind, entry: &Entry) -> bool {
    let begins = entry.text.starts_with(TAKES_OVER)
        || (agent == AgentKind::Opencode && entry.text.contains(&format!("\n\n{TAKES_OVER}")));
    entry.who == Who::Owner && begins && entry.text.contains("/.switchyard/handover-")
}

/// The place (engine, entry) of every entry, oldest first. The entries of one engine keep their
/// order; one without a time goes with the one before it.
fn in_order(read: &[Conversations]) -> Vec<(usize, usize)> {
    let mut order = Vec::new();
    for (engine, conversations) in read.iter().enumerate() {
        let mut latest = conversations.entries.iter().find_map(|entry| entry.at);
        for (place, entry) in conversations.entries.iter().enumerate() {
            latest = latest.max(entry.at);
            order.push((latest, engine, place));
        }
    }
    order.sort();
    order
        .into_iter()
        .map(|(_, engine, place)| (engine, place))
        .collect()
}

fn write_history(
    path: &Path,
    title: &str,
    read: &[Conversations],
    order: &[(usize, usize)],
    mark: Option<(usize, AgentKind)>,
) -> std::io::Result<u32> {
    let parts: Vec<Part> = read
        .iter()
        .filter(|engine| !engine.entries.is_empty())
        .map(|engine| Part {
            agent_name: kinds::of(engine.agent).name.into(),
            from: engine.entries.iter().filter_map(|e| e.at).min(),
            to: engine.entries.iter().filter_map(|e| e.at).max(),
        })
        .collect();
    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?;
    let mut writer = Writer::new(BufWriter::new(file), title, &parts)?;
    let mut current = None;
    for (at, &(engine, place)) in order.iter().enumerate() {
        if let Some((_, paused)) = mark.filter(|(before, _)| *before == at) {
            writer.note(&format!("{} was paused here.", kinds::of(paused).name))?;
        }
        if current != Some(engine) {
            writer.part(kinds::of(read[engine].agent).name)?;
            current = Some(engine);
        }
        writer.entry(&read[engine].entries[place])?;
    }
    writer.finish()
}

/// An entry's text as the first message quotes it, and whether that is not all of it.
fn quote(entry: &Entry) -> (String, bool) {
    let text = &entry.text;
    if entry.who != Who::Output {
        return cut_to(text, QUOTE_BYTES);
    }
    if text.len() <= 2 * OUTPUT_END_BYTES {
        return (text.clone(), false);
    }
    let head = &text[..text.floor_char_boundary(OUTPUT_END_BYTES)];
    let tail = &text[text.ceil_char_boundary(text.len() - OUTPUT_END_BYTES)..];
    (format!("{head}{CUT_MARK}{tail}"), true)
}

/// At most `limit` bytes of a text, the mark of the cut included.
fn cut_to(text: &str, limit: usize) -> (String, bool) {
    if text.len() <= limit {
        return (text.to_string(), false);
    }
    let head = &text[..text.floor_char_boundary(limit - CUT_MARK.len())];
    (format!("{head}{CUT_MARK}"), true)
}

#[cfg(test)]
mod tests;
