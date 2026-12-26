//! Which files an agent read and changed (`sessions.files`), from the tool calls that its hooks
//! report. Paths only: nothing of what a file holds or of what was written is kept.

use super::kinds::can;
use super::own_file;
use super::*;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeSet, HashSet};
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant};
use switchyard_proto::{
    Against, HookEvent, SeenCounts, SeenFile, SeenFiles, SeenMore, SessionFiles, LOCAL_HOST,
};

/// How long the computer of an agent is waited for.
const ANSWER_LIMIT: Duration = Duration::from_millis(10_500);

/// What the question answers by `until`; nothing when it fails, and `silent` when it is late.
async fn by<T, E>(
    until: tokio::time::Instant,
    silent: &mut bool,
    asked: impl std::future::Future<Output = Result<T, E>>,
) -> Option<T> {
    match tokio::time::timeout_at(until, asked).await {
        Ok(answer) => answer.ok(),
        Err(_) => {
            *silent = true;
            None
        }
    }
}

/// Paths kept for one agent.
const KEPT: usize = 5000;
/// Of each list, how many are sent.
const SENT: usize = 500;
/// The file is written whole, so not at every tool call: at most this often, and when a turn
/// ends.
const WRITE_EVERY: Duration = Duration::from_secs(2);

#[derive(Default)]
pub(crate) struct FilesSeen(Mutex<HashMap<String, Held>>);

#[derive(Default)]
struct Held {
    record: Record,
    written: Option<Instant>,
    /// Something is not in the file yet.
    dirty: bool,
    /// A write of it is to come.
    due: bool,
    /// Said with the next answer, once: the file that was kept could not be read.
    note: Option<String>,
}

/// `files.json` of a session.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Record {
    since: Option<DateTime<Utc>>,
    read: Vec<SeenFile>,
    changed: Vec<SeenFile>,
    created: Vec<SeenFile>,
    unread_changed: Vec<String>,
    /// Files that the first message names; absent until there was one.
    given: Option<Vec<String>>,
    /// How many of each list were dropped for the limit.
    dropped: SeenMore,
}

#[derive(Clone, Copy)]
enum Kind {
    Read { partial: bool },
    Changed,
    Created,
}

impl FilesSeen {
    pub(super) fn forget(&self, session_id: &str) {
        self.lock().remove(session_id);
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, Held>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl Record {
    fn has_read(&self, path: &str) -> bool {
        self.read.iter().any(|f| f.path == path)
    }

    fn note(&mut self, kind: Kind, path: String, worker: Option<&str>, now: DateTime<Utc>) {
        self.since.get_or_insert(now);
        // What the agent made stays one entry, in "created", when it changes it.
        let kind = match kind {
            Kind::Changed if self.created.iter().any(|f| f.path == path) => Kind::Created,
            kind => kind,
        };
        if matches!(kind, Kind::Changed)
            && !self.has_read(&path)
            && !self.unread_changed.contains(&path)
        {
            self.unread_changed.push(path.clone());
            let over = self.unread_changed.len().saturating_sub(KEPT);
            self.unread_changed.drain(..over);
        }
        let (list, partial) = match kind {
            Kind::Read { partial } => (&mut self.read, partial),
            Kind::Changed => (&mut self.changed, false),
            Kind::Created => (&mut self.created, false),
        };
        let at = match list.iter().position(|f| f.path == path) {
            Some(at) => at,
            None => {
                list.push(SeenFile {
                    path,
                    partial,
                    first_at: Some(now),
                    ..Default::default()
                });
                list.len() - 1
            }
        };
        let file = &mut list[at];
        file.times = file.times.saturating_add(1);
        // Read whole once: it is no longer only a part that was seen.
        file.partial &= partial;
        file.last_at = Some(now);
        if let Some(worker) = worker {
            if file.workers.len() < 10 && !file.workers.iter().any(|w| w == worker) {
                file.workers.push(worker.to_string());
            }
        }
        self.keep_to_the_limit();
    }

    /// The oldest reads go first.
    fn keep_to_the_limit(&mut self) {
        let over = (self.read.len() + self.changed.len() + self.created.len()).saturating_sub(KEPT);
        let lists = [
            (&mut self.read, &mut self.dropped.read),
            (&mut self.changed, &mut self.dropped.changed),
            (&mut self.created, &mut self.dropped.created),
        ];
        let mut over = over;
        for (list, dropped) in lists {
            let take = over.min(list.len());
            list.drain(..take);
            *dropped += take as u32;
            over -= take;
        }
    }

    fn counts(&self) -> Option<SeenCounts> {
        let changed: HashSet<&str> = self
            .changed
            .iter()
            .chain(&self.created)
            .map(|f| f.path.as_str())
            .collect();
        self.since.is_some().then_some(SeenCounts {
            read: self.read.len() as u32,
            changed: changed.len() as u32,
        })
    }
}

/// One way to write a path: without `.`, and with `..` taking the name before it, so that one
/// file is one entry. By the words alone: the disk may be on another computer.
fn plain_path(path: &str) -> String {
    let mut plain = PathBuf::new();
    for part in Path::new(path).components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => match plain.components().next_back() {
                Some(Component::Normal(_)) => {
                    plain.pop();
                }
                Some(Component::RootDir) => {}
                _ => plain.push(".."),
            },
            part => plain.push(part),
        }
    }
    plain.to_string_lossy().into_owned()
}

/// A path as it is shown: relative to the agent's folder when it is inside, and without control
/// characters.
fn shown_path(path: &str, folders: &[PathBuf]) -> Option<String> {
    let path = plain_path(path);
    let path = path.as_str();
    let inside = folders
        .iter()
        .find_map(|folder| Path::new(path).strip_prefix(folder).ok());
    let path = match inside {
        Some(rest) => rest.to_string_lossy().into_owned(),
        None => path.to_string(),
    };
    let plain: String = path
        .chars()
        .take(1000)
        .map(|c| match c.is_control() {
            true => c.escape_default().to_string(),
            false => c.to_string(),
        })
        .collect();
    (!plain.is_empty()).then_some(plain)
}

fn folders(session: &Session) -> Vec<PathBuf> {
    let mut folders = vec![PathBuf::from(&session.path)];
    if session.host == LOCAL_HOST {
        folders.extend(std::fs::canonicalize(&session.path).ok());
    }
    folders
}

/// The files of this folder that the message names. Only these are kept, nothing else of it.
fn named_in(message: &str, session: &Session) -> Vec<String> {
    let folder = Path::new(&session.path);
    let mut named = Vec::new();
    for word in message.split_whitespace() {
        let word = word
            .trim_start_matches(['"', '\'', '`', '(', '[', '<', '@'])
            .trim_end_matches(['"', '\'', '`', ')', ']', '>', '.', ',', ':', ';', '?', '!']);
        if word.is_empty() || word.len() > 300 || word.contains("://") {
            continue;
        }
        if folder.join(word).is_file() {
            if let Some(path) = shown_path(word, &folders(session)) {
                if !named.contains(&path) && named.len() < 100 {
                    named.push(path);
                }
            }
        }
    }
    named
}

/// What one tool call did to files.
fn touched(payload: &Value) -> Vec<(Kind, String)> {
    let input = &payload["tool_input"];
    let file = || {
        input["file_path"]
            .as_str()
            .or_else(|| input["notebook_path"].as_str())
            .map(str::to_string)
    };
    let one = |kind| file().map(|path| (kind, path)).into_iter().collect();
    match payload["tool_name"].as_str().unwrap_or_default() {
        "Read" => one(Kind::Read {
            partial: !input["offset"].is_null() || !input["limit"].is_null(),
        }),
        "Edit" | "MultiEdit" | "NotebookEdit" => one(Kind::Changed),
        "Write" if payload["tool_response"]["type"] == "create" => one(Kind::Created),
        "Write" => one(Kind::Changed),
        // Codex: the patch names its files.
        "apply_patch" => input["command"]
            .as_str()
            .unwrap_or_default()
            .lines()
            .filter_map(|line| {
                let heads = [
                    ("*** Add File: ", Kind::Created),
                    ("*** Update File: ", Kind::Changed),
                    ("*** Delete File: ", Kind::Changed),
                ];
                heads.iter().find_map(|(head, kind)| {
                    Some((*kind, line.strip_prefix(head)?.trim().to_string()))
                })
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// The last `SENT` that the query finds, and how many are not sent.
fn sent(list: Vec<SeenFile>, query: &str, dropped: u32) -> (Vec<SeenFile>, u32) {
    let mut list: Vec<SeenFile> = list
        .into_iter()
        .filter(|f| f.path.to_lowercase().contains(query))
        .collect();
    let over = list.len().saturating_sub(SENT);
    list.drain(..over);
    (list, over as u32 + dropped)
}

impl Engine {
    fn files_file(&self, id: &str) -> PathBuf {
        self.cfg
            .data_dir
            .join("sessions")
            .join(id)
            .join("files.json")
    }

    fn with_files<T>(&self, id: &str, run: impl FnOnce(&mut Held) -> T) -> T {
        let mut all = self.files_seen.lock();
        let held = all.entry(id.to_string()).or_insert_with(|| {
            let (record, problem) = own_file::read_or_say(&self.files_file(id));
            let note = problem.map(|_| {
                "The kept list of files could not be read and was set aside: it counts anew.".into()
            });
            Held {
                record,
                written: None,
                dirty: false,
                due: false,
                note,
            }
        });
        run(held)
    }

    /// `Session.files`.
    pub(crate) fn files_counted(&self, id: &str) -> Option<SeenCounts> {
        self.with_files(id, |held| held.record.counts())
    }

    pub(super) fn note_files(&self, session: &Session, event: &HookEvent) {
        let message = (event.event == "UserPromptSubmit"
            && super::questions::agent_of(&event.payload).is_none())
        .then(|| event.payload["prompt"].as_str())
        .flatten();
        let done = match event.event.as_str() {
            "PostToolUse" => touched(&event.payload),
            _ => Vec::new(),
        };
        let over = matches!(
            event.event.as_str(),
            "Stop" | "StopFailure" | "Interrupt" | "SessionEnd"
        );
        if done.is_empty() && message.is_none() && !over {
            return;
        }
        let folders = folders(session);
        let worker = event.payload["agent_type"]
            .as_str()
            .or_else(|| event.payload["agent_id"].as_str());
        let now = self.now();
        self.with_files(&session.id, |held| {
            let record = &mut held.record;
            for (kind, path) in done {
                if let Some(path) = shown_path(&path, &folders) {
                    record.note(kind, path, worker, now);
                }
            }
            if let Some(message) = message {
                if record.given.is_none() {
                    record.given = Some(match session.host == LOCAL_HOST {
                        true => named_in(message, session),
                        false => Vec::new(),
                    });
                    record.since.get_or_insert(now);
                }
            }
            held.dirty = held.record.since.is_some();
            let now = held.written.is_none_or(|at| at.elapsed() >= WRITE_EVERY);
            if held.dirty && (over || now) {
                self.write_files(&session.id, held);
            } else if held.dirty && !held.due {
                // Also when no later hook comes.
                held.due = true;
                let (engine, id) = (self.arc(), session.id.clone());
                tokio::spawn(async move {
                    tokio::time::sleep(WRITE_EVERY).await;
                    if let Some(held) = engine.files_seen.lock().get_mut(&id) {
                        held.due = false;
                        if held.dirty {
                            engine.write_files(&id, held);
                        }
                    }
                });
            }
        });
    }

    fn write_files(&self, id: &str, held: &mut Held) {
        let file = self.files_file(id);
        let written = serde_json::to_vec(&held.record)
            .map_err(std::io::Error::from)
            .and_then(|text| {
                std::fs::create_dir_all(file.parent().unwrap_or(&self.cfg.data_dir))?;
                own_file::write(&file, &text)
            });
        if let Err(e) = written {
            tracing::warn!("the files of {id} are not kept: {e}");
        }
        held.written = Some(Instant::now());
        held.dirty = false;
    }

    /// At Core's stop: what is not written yet is.
    pub(super) fn files_flush(&self) {
        for (id, held) in self.files_seen.lock().iter_mut() {
            if held.dirty {
                self.write_files(id, held);
            }
        }
    }

    pub(crate) async fn sessions_files(&self, p: SessionFiles) -> ApiResult {
        let session = self.session(&p.id)?;
        let (mut record, note) =
            self.with_files(&p.id, |held| (held.record.clone(), held.note.take()));
        // A host that is not connected: what was kept is still to be shown.
        let ws = self.workspace(&session.host).ok();
        let folder = (!session.path.is_empty())
            .then_some(&ws)
            .and_then(Option::as_ref);

        // What git sees changed and no tool call names.
        let base = session.base_branch.as_deref().unwrap_or("HEAD");
        // A computer that does not answer: what was kept is shown.
        let until = tokio::time::Instant::now() + ANSWER_LIMIT;
        let mut silent = false;
        let changes = match folder {
            Some(ws) => by(until, &mut silent, ws.changed_lines(&session.path, base))
                .await
                .flatten(),
            None => None,
        };
        let named: HashSet<&str> = record
            .changed
            .iter()
            .chain(&record.created)
            .map(|f| f.path.as_str())
            .collect();
        let by_command: BTreeSet<String> = changes
            .into_iter()
            .flat_map(|c| c.files)
            .filter(|f| !f.path.starts_with(".switchyard/") && !named.contains(f.path.as_str()))
            .filter_map(|f| shown_path(&f.path, &[]))
            .collect();
        record
            .changed
            .extend(by_command.into_iter().map(|path| SeenFile {
                path,
                by_command: true,
                ..Default::default()
            }));

        let seen: HashSet<&str> = record
            .read
            .iter()
            .chain(&record.changed)
            .chain(&record.created)
            .map(|f| f.path.as_str())
            .collect();
        // `None`: it cannot be told which files there are.
        let compared: Option<Vec<String>> = match (p.against, folder) {
            (_, None) => None,
            (Against::All, Some(ws)) => {
                let listing = ws.tracked_files(&session.path, Vec::new());
                by(until, &mut silent, listing).await.flatten()
            }
            (Against::Near, Some(ws)) => {
                let near: BTreeSet<String> = seen
                    .iter()
                    .filter(|path| !path.starts_with('/'))
                    .map(|path| match path.rsplit_once('/') {
                        Some((folder, _)) => folder.to_string(),
                        None => String::new(),
                    })
                    .collect();
                match near.is_empty() {
                    true => Some(Vec::new()),
                    false => {
                        let near = near.into_iter().collect();
                        let listing = ws.tracked_files(&session.path, near);
                        by(until, &mut silent, listing).await.flatten()
                    }
                }
            }
            (Against::Given, Some(ws)) => {
                let mut given = record.given.clone().unwrap_or_default();
                let attached = by(until, &mut silent, ws.attachments(&session.path)).await;
                // The first message of an agent of another computer is not looked into.
                let known = session.host == LOCAL_HOST && attached.is_some();
                given.extend(
                    attached
                        .unwrap_or_default()
                        .into_iter()
                        .map(|name| format!(".switchyard/attachments/{name}")),
                );
                known.then_some(given)
            }
        };
        let never_known = compared.is_some();
        let compared = compared.unwrap_or_default();
        let query = p.query.unwrap_or_default().to_lowercase();
        let never: BTreeSet<String> = compared
            .iter()
            .filter(|path| !seen.contains(path.as_str()))
            .filter(|path| path.to_lowercase().contains(&query))
            .filter_map(|path| shown_path(path, &[]))
            .collect();
        let never_total = never.len() as u32;

        let reads_known = can(session.agent).reads_known;
        let (read, more_read) = sent(record.read, &query, record.dropped.read);
        let (changed, more_changed) = sent(record.changed, &query, record.dropped.changed);
        let (created, more_created) = sent(record.created, &query, record.dropped.created);
        let more = SeenMore {
            read: more_read,
            changed: more_changed,
            created: more_created,
            never: never_total.saturating_sub(SENT as u32),
        };
        let mut unread_changed = record.unread_changed;
        // A file that is gone again is nothing to look at. Only this computer's disk is asked.
        let folder = Path::new(&session.path);
        let gone = |p: &str| session.host == LOCAL_HOST && !folder.join(p).exists();
        unread_changed.retain(|p| reads_known && p.to_lowercase().contains(&query) && !gone(p));
        let over = unread_changed.len().saturating_sub(SENT);
        unread_changed.drain(..over);
        to_value(&SeenFiles {
            tool: session.agent,
            reads_known,
            since: record.since,
            read,
            changed,
            created,
            unread_changed,
            never: never.into_iter().take(SENT).collect(),
            never_total,
            never_known,
            notes: note
                .into_iter()
                .chain(silent.then(|| {
                    let host = match session.host.as_str() {
                        LOCAL_HOST => "This computer",
                        host => host,
                    };
                    format!("{host} did not answer in time; this is what was kept.")
                }))
                .collect(),
            more: (more != SeenMore::default()).then_some(more),
        })
    }
}
