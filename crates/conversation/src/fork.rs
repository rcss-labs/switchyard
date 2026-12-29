//! Codex's `/fork` begins a log that holds only what came after it: the `history_base` of its
//! first line says where in the parent's log what came before ends.

use crate::{take_line, Taken};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{self, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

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
}

impl Chain {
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
            // A log that cannot be looked at is asked for whole, so that reading it says so.
            let length = std::fs::metadata(&file).map_or(u64::MAX, |m| m.len());
            self.take(file, length, &mut out);
        }
        Some(out)
    }

    /// Adds what came before the log `file` began, the oldest first.
    fn before(
        &mut self,
        file: &Path,
        files_of: &mut dyn FnMut(&str) -> Vec<PathBuf>,
        seen: &mut HashSet<String>,
        out: &mut Pieces,
    ) {
        let base = match base_of(file) {
            Origin::Whole => return,
            Origin::Fork(base) if seen.insert(base.thread.clone()) => base,
            _ => {
                out.broken = Some(Broken::Unread);
                return;
            }
        };
        let mut files = sorted(files_of(&base.thread));
        // The offsets are those of the log that was being written at the fork.
        let Some(last) = files.pop() else {
            out.broken = Some(Broken::Missing);
            return;
        };
        let Ok(Some(end)) = cut(&last, &base) else {
            out.broken = Some(Broken::Unread);
            return;
        };
        self.before(files.first().unwrap_or(&last), files_of, seen, out);
        for file in files {
            let length = std::fs::metadata(&file).map_or(u64::MAX, |m| m.len());
            self.take(file, length, out);
        }
        self.take(last, end, out);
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
    /// It says it has a base, in a form that is not understood.
    Unknown,
}

fn base_of(file: &Path) -> Origin {
    let mut line = Vec::new();
    let read = File::open(file).and_then(|f| take_line(&mut BufReader::new(f), &mut line));
    // A log that cannot be read says so when it is read.
    let Ok(Taken::Line) = read else {
        return Origin::Whole;
    };
    let Ok(value) = serde_json::from_slice::<Value>(&line) else {
        return Origin::Whole;
    };
    let base = &value["payload"]["history_base"];
    if value["type"] != "session_meta" || base.is_null() {
        return Origin::Whole;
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

/// How many bytes of the parent's log came before the fork: its byte offset when that ends a line
/// of the file, else where its ordinal says. None when neither fits.
fn cut(file: &Path, base: &Base) -> io::Result<Option<u64>> {
    let mut log = File::open(file)?;
    let length = log.metadata()?.len();
    if let Some(end) = base.end_byte.filter(|end| *end <= length) {
        let mut last = [b'\n'];
        if end > 0 {
            log.seek(SeekFrom::Start(end - 1))?;
            log.read_exact(&mut last)?;
        }
        if last == [b'\n'] {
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
