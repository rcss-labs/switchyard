//! Codex's `/fork` begins a log that holds only what came after it: the `history_base` of its
//! first line says where in the parent's log what came before ends. A fork of a legacy log, and
//! one that was migrated, has no `history_base` but holds a copy of what came before.

use crate::{record, take_line, Taken, LINE_BYTES};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{self, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::Instant;

/// The bytes `from..to` of one log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Piece {
    pub path: PathBuf,
    pub from: u64,
    pub to: u64,
}

/// Why what came before a fork is not all there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Broken {
    /// A parent has no log.
    Missing,
    /// A parent is not as the fork says, or the logs name each other.
    Unread,
}

/// What to read of one conversation, in order.
#[derive(Debug, Default)]
pub struct Pieces {
    pub pieces: Vec<Piece>,
    pub broken: Option<Broken>,
}

/// The conversations of one agent, so that what a fork and its parent share is read once.
#[derive(Default)]
pub struct Chain {
    /// How far into each log the pieces so far reach.
    taken: HashMap<PathBuf, u64>,
    /// When looking for a fork point is given up.
    deadline: Option<Instant>,
}

impl Chain {
    pub fn until(deadline: Instant) -> Self {
        Self {
            deadline: Some(deadline),
            ..Self::default()
        }
    }

    /// `files_of` gives the logs of a conversation. None when this one has none.
    pub fn pieces(
        &mut self,
        id: &str,
        files_of: &mut dyn FnMut(&str) -> Vec<PathBuf>,
    ) -> Option<Pieces> {
        let files = sorted(files_of(id));
        let first = files.first()?;
        let mut out = Pieces::default();
        let mut seen = HashSet::from([id.to_string()]);
        self.before(first, files_of, &mut seen, &mut out);
        for file in files {
            self.take_whole(file, &mut out);
        }
        Some(out)
    }

    /// Adds what came before the log `file` began, the oldest first. Of a log that holds a copy of
    /// it, the copy is marked as taken.
    fn before(
        &mut self,
        file: &Path,
        files_of: &mut dyn FnMut(&str) -> Vec<PathBuf>,
        seen: &mut HashSet<String>,
        out: &mut Pieces,
    ) {
        let origin = origin_of(file);
        let parent = match &origin {
            Origin::Whole => return,
            Origin::Fork(base) => &base.thread,
            Origin::Copied(parent) => parent,
            Origin::Unknown => {
                out.broken = Some(Broken::Unread);
                return;
            }
        };
        if !seen.insert(parent.clone()) {
            out.broken = Some(Broken::Unread);
            return;
        }
        let mut files = sorted(files_of(parent));
        // The offsets are those of the log that was being written at the fork.
        let Some(last) = files.pop() else {
            // A copy that begins with its parent's first line holds all of it.
            if !(matches!(origin, Origin::Copied(_)) && holds_meta_of(file, parent)) {
                out.broken = Some(Broken::Missing);
            }
            return;
        };
        let (end, own) = match &origin {
            Origin::Fork(base) => (cut(&last, base, self.deadline), None),
            _ => match common(file, &last, self.deadline) {
                Ok(Some((own, end))) => (Ok(Some(end)), Some(own)),
                _ => (Ok(None), None),
            },
        };
        let Ok(Some(end)) = end else {
            out.broken = Some(Broken::Unread);
            return;
        };
        self.before(files.first().unwrap_or(&last), files_of, seen, out);
        for file in files {
            self.take_whole(file, out);
        }
        self.take(last, end, out);
        if let Some(own) = own {
            let taken = self.taken.entry(file.to_path_buf()).or_default();
            *taken = own.max(*taken);
        }
    }

    fn take_whole(&mut self, path: PathBuf, out: &mut Pieces) {
        // A log that cannot be looked at is asked for whole, so that reading it says so.
        let length = std::fs::metadata(&path).map_or(u64::MAX, |m| m.len());
        self.take(path, length, out);
    }

    fn take(&mut self, path: PathBuf, to: u64, out: &mut Pieces) {
        let taken = self.taken.entry(path.clone()).or_default();
        if to > *taken {
            out.pieces.push(Piece {
                path,
                from: *taken,
                to,
            });
            *taken = to;
        }
    }
}

struct Base {
    thread: String,
    end_byte: Option<u64>,
    end_ordinal: Option<u64>,
}

enum Origin {
    /// The log holds all of its conversation.
    Whole,
    Fork(Base),
    /// Forked from this one with no base: what came before is copied into the log.
    Copied(String),
    /// Its first line, or its base, is not understood.
    Unknown,
}

fn origin_of(file: &Path) -> Origin {
    let mut line = Vec::new();
    let read = File::open(file).and_then(|f| take_line(&mut BufReader::new(f), &mut line));
    match read {
        Ok(Taken::Line) => {}
        // Nothing to read, or a log that says so when it is read.
        _ => return Origin::Whole,
    }
    let Ok(value) = serde_json::from_slice::<Value>(&line) else {
        // Only a fork's is named as one; the line itself is named when it is read.
        let fork = [&b"\"history_base\""[..], b"\"forked_from_id\""]
            .iter()
            .any(|key| line.windows(key.len()).any(|part| part == *key));
        return if fork { Origin::Unknown } else { Origin::Whole };
    };
    if value["type"] != "session_meta" {
        return Origin::Whole;
    }
    let base = &value["payload"]["history_base"];
    if base.is_null() {
        return match value["payload"]["forked_from_id"].as_str() {
            Some(parent) => Origin::Copied(parent.to_string()),
            None => Origin::Whole,
        };
    }
    let base = Base {
        thread: base["thread_id"].as_str().unwrap_or("").to_string(),
        end_byte: base["end_byte_offset"].as_u64(),
        end_ordinal: base["end_ordinal_exclusive"].as_u64(),
    };
    if base.thread.is_empty() || (base.end_byte.is_none() && base.end_ordinal.is_none()) {
        return Origin::Unknown;
    }
    Origin::Fork(base)
}

/// Whether the second line of a copy is the first of its parent's log.
fn holds_meta_of(file: &Path, parent: &str) -> bool {
    let second = || -> io::Result<Vec<u8>> {
        let mut reader = BufReader::new(File::open(file)?);
        let mut line = Vec::new();
        take_line(&mut reader, &mut line)?;
        take_line(&mut reader, &mut line)?;
        Ok(line)
    };
    second()
        .ok()
        .and_then(|line| serde_json::from_slice::<Value>(&line).ok())
        .is_some_and(|v| v["type"] == "session_meta" && v["payload"]["id"] == parent)
}

fn in_time(deadline: Option<Instant>) -> io::Result<()> {
    if deadline.is_some_and(|deadline| Instant::now() >= deadline) {
        return Err(io::ErrorKind::TimedOut.into());
    }
    Ok(())
}

/// The next line that is not a `session_meta`; Null for one that is not understood.
fn turn_line(reader: &mut BufReader<File>, line: &mut Vec<u8>) -> io::Result<Option<Value>> {
    while let Taken::Line | Taken::TooLong = take_line(reader, line)? {
        let value = serde_json::from_slice::<Value>(line).unwrap_or(Value::Null);
        if value["type"] != "session_meta" {
            return Ok(Some(value));
        }
    }
    Ok(None)
}

/// Whether a line of a copy is this line of the parent. Codex writes a copy anew: times, ordinals,
/// the thread's id and fields it has gained since are not compared.
fn alike(copy: &Value, original: &Value) -> bool {
    let (a, b) = (&copy["payload"], &original["payload"]);
    copy["type"] == original["type"]
        && [
            "type",
            "turn_id",
            "message",
            "call_id",
            "arguments",
            "input",
            "output",
            "content",
        ]
        .iter()
        .all(|key| a[*key] == b[*key])
        && a["item"]["content"] == b["item"]["content"]
        && a["info"]["total_token_usage"] == b["info"]["total_token_usage"]
}

/// How far the copy in `fork` and the parent's log go alike: the bytes of each. None when nothing that was said or done is in it.
fn common(fork: &Path, parent: &Path, deadline: Option<Instant>) -> io::Result<Option<(u64, u64)>> {
    let mut fork = BufReader::new(File::open(fork)?);
    let mut parent = BufReader::new(File::open(parent)?);
    let mut line = Vec::new();
    let mut ends = (0, 0);
    let mut said = false;
    loop {
        in_time(deadline)?;
        let Some(copy) = turn_line(&mut fork, &mut line)? else {
            break;
        };
        let Some(original) = turn_line(&mut parent, &mut line)? else {
            break;
        };
        if !alike(&copy, &original) {
            break;
        }
        said = said || !record::codex(&copy).is_empty();
        ends = (fork.stream_position()?, parent.stream_position()?);
    }
    Ok(said.then_some(ends))
}

/// Whether byte `end` of the log ends a line, and that line is the last before the fork.
fn ends_at(log: &mut File, end: u64, ordinal: Option<u64>) -> io::Result<bool> {
    let mut tail = Vec::new();
    let mut from = end;
    // Back until the line end before the last line is in `tail`.
    while from > 0 && tail.len() <= LINE_BYTES {
        let step = from.min(64 * 1024);
        from -= step;
        let mut chunk = vec![0; step as usize];
        log.seek(SeekFrom::Start(from))?;
        log.read_exact(&mut chunk)?;
        chunk.extend_from_slice(&tail);
        tail = chunk;
        if tail[..tail.len() - 1].contains(&b'\n') {
            break;
        }
    }
    if end > 0 && tail.last() != Some(&b'\n') {
        return Ok(false);
    }
    let Some(ordinal) = ordinal else {
        return Ok(true);
    };
    let last = tail
        .split(|b| *b == b'\n')
        .rev()
        .find(|line| !line.is_empty());
    let value = last.and_then(|line| serde_json::from_slice::<Value>(line).ok());
    Ok(value
        .and_then(|v| v["ordinal"].as_u64())
        .and_then(|n| n.checked_add(1))
        == Some(ordinal))
}

/// How many bytes of the parent's log came before the fork: its byte offset when the line that
/// ends there is the last one, else where its ordinal says. None when neither fits.
fn cut(file: &Path, base: &Base, deadline: Option<Instant>) -> io::Result<Option<u64>> {
    let mut log = File::open(file)?;
    let length = log.metadata()?.len();
    if let Some(end) = base.end_byte.filter(|end| *end <= length) {
        if ends_at(&mut log, end, base.end_ordinal)? {
            return Ok(Some(end));
        }
    }
    let Some(end) = base.end_ordinal else {
        return Ok(None);
    };
    log.rewind()?;
    let mut reader = BufReader::new(log);
    let mut line = Vec::new();
    let mut before = 0;
    let mut newest = None;
    while let Taken::Line | Taken::TooLong = take_line(&mut reader, &mut line)? {
        in_time(deadline)?;
        let value = serde_json::from_slice::<Value>(&line).ok();
        if let Some(ordinal) = value.and_then(|v| v["ordinal"].as_u64()) {
            if ordinal >= end {
                return Ok(Some(before));
            }
            newest = Some(ordinal);
        }
        before = reader.stream_position()?;
    }
    // The file ends here: it must reach the fork point.
    Ok((newest.and_then(|n| n.checked_add(1)) == Some(end)).then_some(before))
}

fn sorted(mut files: Vec<PathBuf>) -> Vec<PathBuf> {
    files.sort_by(|a, b| a.file_name().cmp(&b.file_name()));
    files
}
