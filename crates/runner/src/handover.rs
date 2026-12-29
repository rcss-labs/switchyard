//! Handing an agent's conversation to another engine: what is read of each engine's
//! conversation, and the history file written beside the agent's work.

use crate::ops::{exited_within, session_dir, uuid_like, OpError, OpResult};
use crate::programs::ProgramFinder;
use crate::usage;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashSet};
use std::fs::File;
use std::io::{BufRead, BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use switchyard_conversation::fork::{Broken, Chain};
use switchyard_conversation::history::{self, Part, Writer};
use switchyard_conversation::{Entry, Who, TAKES_OVER, TOO_LONG_LINE, UNREADABLE_LINE};
use switchyard_proto::{kinds, AgentKind};
use switchyard_workspace::git::Git;
use switchyard_workspace::safeio::Dir;
use switchyard_workspace::WorkspaceError;

/// One engine whose conversations are asked for, the earlier ones first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EngineAsk {
    pub agent: AgentKind,
    pub conversations: Vec<String>,
    /// Only fills `since_first`: the conversations are always read whole.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<DateTime<Utc>>,
}

/// Words that the first message may cut, so the history holds them whole. No `Debug`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Aside {
    pub label: String,
    pub text: String,
}

impl std::fmt::Debug for Aside {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("Aside")
    }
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
    /// The time of the newest entry that was read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub newest: Option<DateTime<Utc>>,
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
    pub limit: Duration,
}

/// `latest` holds at most this much text, and each of its entries and `first` at most `QUOTE_BYTES`.
const LATEST_BYTES: usize = 64 * 1024;
const QUOTE_BYTES: usize = 8 * 1024;
/// Of a quoted output its first and its last part of this size.
const OUTPUT_END_BYTES: usize = 1024;
/// A history that is added to is not larger than this.
const HISTORY_BYTES: u64 = 512 * 1024 * 1024;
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
const MAY_SHOW_IN_GIT: &str =
    "Git could not be asked to leave out the history file, so it may show up in git.";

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
    /// What a Codex fork began from; the fork's own part was read.
    Before(Broken),
}

/// Whether a log is still being written while it is read.
#[derive(Clone, Copy)]
enum Log {
    /// Its engine has stopped: a last line without its end is a gap.
    Ended,
    /// A page of it may be read in the middle of a line.
    Written,
}

impl Log {
    fn read(
        self,
        agent: AgentKind,
        from: impl BufRead,
        each: &mut dyn FnMut(Entry),
    ) -> std::io::Result<()> {
        match self {
            Log::Ended => switchyard_conversation::read(agent, from, each),
            Log::Written => switchyard_conversation::read_live(agent, from, each).map(drop),
        }
    }
}

impl Sources<'_> {
    /// Adds `asides` to the history of the session, which is begun if there is none.
    pub fn keep_asides(
        &self,
        git: &Git,
        session_id: &str,
        folder: &str,
        asides: &[Aside],
    ) -> OpResult<()> {
        self.check_session(session_id)?;
        let _writing = Writing::start(self.data_dir.join(session_id))?;
        let folder = Path::new(folder);
        if !folder.is_absolute() || !folder.is_dir() {
            return Err(OpError("not a folder".into()));
        }
        let state = state_dir(folder)?;
        let _ = git.ignore_state_dir_in_work_tree(folder);
        let dir = open_state_dir(git, folder)?;
        let name = format!("handover-{session_id}.md");
        let mut old = dir.open_regular_for_read(&name, HISTORY_BYTES)?;
        replace(&dir, &state, &name, |mut file| {
            if let Some(old) = &mut old {
                std::io::copy(old, &mut file)?;
            }
            for aside in asides {
                history::aside(&mut file, &aside.label, &aside.text)?;
            }
            file.flush()
        })
    }

    pub fn write(
        &self,
        git: &Git,
        session_id: &str,
        folder: &str,
        title: &str,
        engines: &[EngineAsk],
        asides: &[Aside],
    ) -> OpResult<HandoverWritten> {
        self.check_session(session_id)?;
        let _writing = Writing::start(self.data_dir.join(session_id))?;
        let deadline = Instant::now() + self.limit;
        let folder = Path::new(folder);
        if !folder.is_absolute() || !folder.is_dir() {
            return Err(OpError("not a folder".into()));
        }
        let state = state_dir(folder)?;
        let hidden = git.ignore_state_dir_in_work_tree(folder);

        let read: Vec<Conversations> = engines
            .iter()
            .map(|engine| self.read(session_id, engine, folder, deadline, Log::Ended))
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

        // Opened now and written through: the reading took a while, and the folder is the
        // agent's to change.
        let dir = open_state_dir(git, folder)?;
        let name = format!("handover-{session_id}.md");
        let path = state.join(&name);
        let count = replace(&dir, &state, &name, |file| {
            write_history(file, title, &read, &order, mark, asides)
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
            bytes += serde_json::to_string(&entry).map_or(LATEST_BYTES, |json| json.len() + 1);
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
            newest: order.iter().filter_map(|at| entry_at(at).at).max(),
            gaps: read
                .into_iter()
                .flat_map(|engine| engine.gaps)
                .chain(hidden.err().map(|_| MAY_SHOW_IN_GIT.to_string()))
                .collect(),
        })
    }

    pub fn page(
        &self,
        session_id: &str,
        folder: Option<&str>,
        engine: &EngineAsk,
        from: Option<u32>,
        count: u32,
    ) -> OpResult<ConversationPage> {
        self.check_session(session_id)?;
        let folder = folder.map(Path::new).filter(|folder| folder.is_dir());
        let deadline = Instant::now() + self.limit;
        let folder = folder.unwrap_or(self.home);
        let read = self.read(session_id, engine, folder, deadline, Log::Written);
        let total = read.entries.len();
        let count = count as usize;
        let start = match from {
            Some(from) => total.min(from as usize),
            None => total.saturating_sub(count),
        };
        let end = total.min(start.saturating_add(count));
        let paged = |entry: &Entry| {
            let (text, cut) = cut_to(&entry.text, PAGE_TEXT_BYTES, char::len_utf8);
            PagedEntry {
                at: entry.at,
                who: entry.who,
                text,
                cut,
            }
        };
        // The apps page backwards, so a page keeps its end: what does not fit is left out at its
        // start, and `from` says where it begins.
        let mut entries = Vec::new();
        let mut bytes = 0;
        for entry in read.entries[start..end].iter().rev() {
            let entry = paged(entry);
            bytes += serde_json::to_string(&entry).map_or(PAGE_BYTES, |json| json.len());
            if bytes > PAGE_BYTES {
                break;
            }
            entries.push(entry);
        }
        entries.reverse();
        let first = end - entries.len();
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
    fn read(
        &self,
        session_id: &str,
        ask: &EngineAsk,
        folder: &Path,
        deadline: Instant,
        log: Log,
    ) -> Conversations {
        let name = kinds::of(ask.agent).name;
        let mut entries = Vec::new();
        let mut gaps: Vec<String> = Vec::new();
        let mut asked = HashSet::new();
        let mut chain = Chain::until(deadline);
        let mut rollouts = None;
        for id in ask.conversations.iter().filter(|id| asked.insert(*id)) {
            // It names a file or an argument of a program.
            let plain = !id.is_empty()
                && id
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
            let result = match ask.agent {
                _ if !plain => Err(Failure::NotFound),
                AgentKind::Opencode => self.read_opencode(id, folder, deadline, &mut entries),
                AgentKind::Codex => {
                    let rollouts = rollouts.get_or_insert_with(|| self.rollouts(session_id));
                    read_codex(&mut chain, rollouts, id, deadline, log, &mut entries)
                }
                AgentKind::Claude => self.read_claude(id, deadline, log, &mut entries),
            };
            let Err(failure) = result else {
                continue;
            };
            let what = match failure {
                Failure::NotFound | Failure::Before(Broken::Missing) => "found",
                Failure::Unread | Failure::Before(Broken::Unread) => "read",
            };
            let which = match failure {
                Failure::Before(_) => "What came before a /fork in the conversation",
                _ => "The conversation",
            };
            let gap = format!("{which} of {name} could not be {what}.");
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
            .filter(|e| {
                e.who == Who::Missing && [UNREADABLE_LINE, TOO_LONG_LINE].contains(&e.text.as_str())
            })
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

    fn read_claude(
        &self,
        id: &str,
        deadline: Instant,
        log: Log,
        entries: &mut Vec<Entry>,
    ) -> Result<(), Failure> {
        let projects = self.programs.claude_home(self.home).join("projects");
        let file = usage::find_transcript(&projects, id).ok_or(Failure::NotFound)?;
        let read = File::open(file).and_then(|inner| {
            let each = &mut |entry| entries.push(entry);
            let file = Until { inner, deadline };
            log.read(AgentKind::Claude, BufReader::new(file), each)
        });
        read.map_err(|_| Failure::Unread)
    }

    /// Codex's logs, listed once for a whole reading: those in the `CODEX_HOME` of an earlier
    /// version, then those in the owner's.
    fn rollouts(&self, session_id: &str) -> [Vec<PathBuf>; 2] {
        let mut listed = [Vec::new(), Vec::new()];
        if let Some(old) = session_dir(self.data_dir, session_id) {
            usage::collect_rollouts(&old.join(".switchyard/sessions"), 0, &mut listed[0]);
        }
        let owners = self.programs.codex_home(self.home).join("sessions");
        usage::collect_rollouts(&owners, 0, &mut listed[1]);
        listed
    }

    /// Runs `yard conversation` and takes its entries as they come. What it writes to stderr is
    /// not kept.
    fn read_opencode(
        &self,
        id: &str,
        folder: &Path,
        deadline: Instant,
        entries: &mut Vec<Entry>,
    ) -> Result<(), Failure> {
        if Instant::now() >= deadline {
            return Err(Failure::Unread);
        }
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

        let deadline = deadline.min(Instant::now() + self.opencode_limit);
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

/// With what a fork began from, as far as `chain` has not read it.
fn read_codex(
    chain: &mut Chain,
    rollouts: &[Vec<PathBuf>; 2],
    id: &str,
    deadline: Instant,
    log: Log,
    entries: &mut Vec<Entry>,
) -> Result<(), Failure> {
    // The earlier version's home first, as `find_codex_conversation` does.
    let mut files_of = |id: &str| {
        let mut of_home = rollouts.iter().map(|files| {
            let own = files.iter().filter(|file| usage::is_of(file, id));
            own.cloned().collect::<Vec<_>>()
        });
        of_home.find(|files| !files.is_empty()).unwrap_or_default()
    };
    let pieces = chain.pieces(id, &mut files_of).ok_or(Failure::NotFound)?;
    let mut result = match pieces.broken {
        Some(broken) => Err(Failure::Before(broken)),
        None => Ok(()),
    };
    for piece in pieces.pieces {
        let read = File::open(piece.path).and_then(|mut inner| {
            inner.seek(SeekFrom::Start(piece.from))?;
            let file = Until {
                inner: inner.take(piece.to - piece.from),
                deadline,
            };
            let each = &mut |entry| entries.push(entry);
            log.read(AgentKind::Codex, BufReader::new(file), each)
        });
        if read.is_err() {
            result = Err(Failure::Unread);
        }
    }
    result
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
    // An engine without any time comes after those asked before it.
    let mut so_far = None;
    for (engine, conversations) in read.iter().enumerate() {
        let mut latest = conversations
            .entries
            .iter()
            .find_map(|entry| entry.at)
            .or(so_far);
        for (place, entry) in conversations.entries.iter().enumerate() {
            latest = latest.max(entry.at);
            order.push((latest, engine, place));
        }
        so_far = so_far.max(latest);
    }
    order.sort();
    order
        .into_iter()
        .map(|(_, engine, place)| (engine, place))
        .collect()
}

fn state_dir(folder: &Path) -> OpResult<PathBuf> {
    let state = folder.join(".switchyard");
    if std::fs::symlink_metadata(&state).is_ok_and(|m| m.is_symlink()) {
        return Err(OpError(format!("{} is a link", state.display())));
    }
    Ok(state)
}

/// The state folder, made if need be, with its `.gitignore` where git does not track it.
fn open_state_dir(git: &Git, folder: &Path) -> OpResult<Dir> {
    let opened = Dir::open(&std::fs::canonicalize(folder)?)?;
    match opened.mkdir(".switchyard") {
        Ok(()) | Err(WorkspaceError::DestinationExists(_)) => {}
        Err(e) => return Err(e.into()),
    }
    let state = folder.join(".switchyard");
    let dir = opened
        .subdir(".switchyard")
        .map_err(|_| OpError(format!("{} is a link or not a folder", state.display())))?;
    if !git.state_dir_is_tracked(folder) {
        match dir.create_private(".gitignore") {
            Ok(mut file) => file.write_all(b"*\n")?,
            Err(WorkspaceError::DestinationExists(_)) => {}
            Err(e) => return Err(e.into()),
        }
    }
    Ok(dir)
}

/// Writes a private file beside `name` and puts it in its place.
fn replace<T>(
    dir: &Dir,
    state: &Path,
    name: &str,
    write: impl FnOnce(File) -> std::io::Result<T>,
) -> OpResult<T> {
    if dir.subdir(name).is_ok() {
        return Err(OpError(format!(
            "{} is a folder, not a file: remove it.",
            state.join(name).display()
        )));
    }
    let beside = format!(".tmp-{}", uuid_like());
    let file = dir.create_private(&beside)?;
    let written = write(file).map_err(OpError::from).and_then(|value| {
        dir.rename(&beside, name)?;
        Ok(value)
    });
    written.inspect_err(|_| {
        let _ = dir.unlink(&beside);
    })
}

fn write_history(
    file: File,
    title: &str,
    read: &[Conversations],
    order: &[(usize, usize)],
    mark: Option<(usize, AgentKind)>,
    asides: &[Aside],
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
    for aside in asides {
        writer.aside(&aside.label, &aside.text)?;
    }
    writer.finish()
}

/// An entry's text as the first message quotes it, and whether that is not all of it. It is
/// measured as the answer carries it, escapes included.
fn quote(entry: &Entry) -> (String, bool) {
    let text = &entry.text;
    let ends_only = entry.who == Who::Output && text.len() > 2 * OUTPUT_END_BYTES;
    if !ends_only {
        return cut_to(text, QUOTE_BYTES, quoted_size);
    }
    let head = &text[..text.floor_char_boundary(OUTPUT_END_BYTES)];
    let tail = &text[text.ceil_char_boundary(text.len() - OUTPUT_END_BYTES)..];
    let ends = format!("{head}{CUT_MARK}{tail}");
    (cut_to(&ends, QUOTE_BYTES, quoted_size).0, true)
}

/// What a character takes in a JSON string.
fn quoted_size(c: char) -> usize {
    match c {
        '"' | '\\' | '\n' | '\r' | '\t' | '\u{8}' | '\u{c}' => 2,
        '\0'..='\u{1f}' => 6,
        c => c.len_utf8(),
    }
}

/// A text of at most `limit`, the mark of the cut included, as `size` counts its characters.
fn cut_to(text: &str, limit: usize, size: fn(char) -> usize) -> (String, bool) {
    let room = limit - CUT_MARK.chars().map(size).sum::<usize>();
    let mut used = 0;
    let mut head = 0;
    for (at, c) in text.char_indices() {
        used += size(c);
        if used <= room {
            head = at + c.len_utf8();
        }
        if used > limit {
            return (format!("{}{CUT_MARK}", &text[..head]), true);
        }
    }
    (text.to_string(), false)
}

/// Reads until the time of the whole writing is over.
struct Until<R> {
    inner: R,
    deadline: Instant,
}

impl<R: Read> Read for Until<R> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        if Instant::now() >= self.deadline {
            return Err(std::io::ErrorKind::TimedOut.into());
        }
        self.inner.read(buffer)
    }
}

/// The histories that are being written, one of each agent at a time.
static WRITING: Mutex<BTreeSet<PathBuf>> = Mutex::new(BTreeSet::new());

struct Writing(PathBuf);

impl Writing {
    fn start(agent: PathBuf) -> OpResult<Self> {
        let free = WRITING
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(agent.clone());
        match free {
            true => Ok(Writing(agent)),
            false => Err(OpError(
                "The history of this agent is being written already.".into(),
            )),
        }
    }
}

impl Drop for Writing {
    fn drop(&mut self) {
        WRITING
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.0);
    }
}

#[cfg(test)]
mod tests;
