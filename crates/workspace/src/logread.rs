//! The reader for big logs (docs/api.md, "Logs"), shared by Core and the Runner.
//!
//! One thread per open log reads the file once, then searches it for the filter and looks for
//! new lines. Of a file it keeps in memory only the place of every 256th line and the counts over
//! time; the lines themselves are read again from the file when they are asked for. Nothing of a
//! log is written anywhere, but the unpacked copy of a `.gz` in the cache.

use crate::bundle_summary::{field_level, level_of, written_time, Level};
use crate::copies::with_low_disk_priority;
use chrono::{DateTime, Utc};
use regex::bytes::{Regex, RegexBuilder};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::fs::File;
use std::io::{Read, Write};
use std::os::unix::fs::{DirBuilderExt, FileExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use switchyard_proto::{
    LogBuckets, LogFile, LogFilter, LogFilterState, LogFormat, LogLevel, LogLine, LogLines, LogNow,
    LogPlace, LogState, LogsAt, LogsFilter, LogsLines,
};

/// The logs that are open at once.
pub const OPEN: usize = 4;
/// The most matches that can be looked at.
pub const MATCHES: u64 = 1_000_000;
/// The most that is given to an agent.
pub const GIVEN: u64 = 25 * 1024 * 1024;
/// The most of a line that is shown.
const SHOWN: usize = 64 * 1024;
/// The most of a line that a filter looks at.
const SEARCHED: usize = 4 * 1024 * 1024;
/// The part of a line that is looked at for its time and level.
const LOOKED: usize = 16 * 1024;
/// Read at once while the file is read and searched.
const CHUNK: usize = 1024 * 1024;
/// Read at once for lines that are asked for.
const SMALL: usize = 64 * 1024;
/// A longer line is noted, so that it is not read again to get past it.
const LONG: u64 = 256 * 1024;
/// The place of every this many lines is kept.
const EVERY: u64 = 256;
const SLICES: i64 = 600;
const LINES: u32 = 500;
/// The most bytes of lines in one answer, as JSON.
const ANSWER: usize = 512 * 1024;
const PATTERN: usize = 1000;
const UNPACKED: u64 = 2 * 1024 * 1024 * 1024;
const GROWTH: Duration = Duration::from_secs(2);
/// The start of a file, and the end of what was read of it, kept to see that it is still the
/// same content.
const HEAD: usize = 4 * 1024;
const NONE: i64 = i64::MIN;
const READ_ANEW: &str = "The file was replaced and was read anew.";

/// Why a call is not answered.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Refusal {
    /// No such file, or no such log or filter.
    Missing(String),
    /// The file or the request cannot be taken.
    Refused(String),
}

fn refused(why: impl Into<String>) -> Refusal {
    Refusal::Refused(why.into())
}

/// What `Refusal::Missing` says of an id that is not open here.
pub const NOT_OPEN: &str = "that log is not open";

fn no_log() -> Refusal {
    Refusal::Missing(NOT_OPEN.into())
}

fn no_filter() -> Refusal {
    Refusal::Missing("that filter is over".into())
}

/// What is given to an agent.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Selection {
    pub from_line: Option<u64>,
    pub to_line: Option<u64>,
    pub filter_id: Option<String>,
}

/// Where the next part of a selection begins.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cursor {
    /// The line, or the match, from 1.
    item: u64,
    last: u64,
    offset: u64,
    /// How much of that line was given.
    inside: u64,
    written: u64,
    generation: u64,
    cut: bool,
}

#[derive(Debug)]
pub struct Part {
    pub data: Vec<u8>,
    pub next: Option<Cursor>,
    /// Only the first 25 MB, or the first million matches.
    pub cut: bool,
}

fn read_at(file: &File, at: u64, len: usize) -> std::io::Result<Vec<u8>> {
    let mut out = vec![0; len];
    let mut filled = 0;
    while filled < len {
        match file.read_at(&mut out[filled..], at + filled as u64) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    out.truncate(filled);
    Ok(out)
}

/// Lines out of parts of a file; of a long one only the beginning is kept.
struct Splitter {
    /// Where the line that is not ended yet begins, and how much of it was seen.
    start: u64,
    len: u64,
    head: Vec<u8>,
    keep: usize,
}

impl Splitter {
    fn new(start: u64, keep: usize) -> Splitter {
        Splitter {
            start,
            len: 0,
            head: Vec::new(),
            keep,
        }
    }

    /// Where the next part is to be read.
    fn position(&self) -> u64 {
        self.start + self.len
    }

    fn hold(&mut self, piece: &[u8]) {
        let room = self.keep.saturating_sub(self.head.len());
        self.head.extend_from_slice(&piece[..piece.len().min(room)]);
        self.len += piece.len() as u64;
    }

    /// Calls `line` with the start, the length with its end, and the beginning without it of each
    /// line that `data` ends, until it answers false.
    fn feed(&mut self, data: &[u8], mut line: impl FnMut(u64, u64, &[u8]) -> bool) -> bool {
        let mut rest = data;
        for end in memchr::memchr_iter(b'\n', data) {
            let used = data.len() - rest.len();
            let piece = &rest[..end - used];
            rest = &rest[end - used + 1..];
            let more = if self.len == 0 {
                let len = piece.len() as u64 + 1;
                let more = line(self.start, len, &piece[..piece.len().min(self.keep)]);
                self.start += len;
                more
            } else {
                self.hold(piece);
                let len = self.len + 1;
                let more = line(self.start, len, &self.head);
                self.start += len;
                self.len = 0;
                self.head.clear();
                more
            };
            if !more {
                return false;
            }
        }
        self.hold(rest);
        true
    }
}

/// Takes the colour and title codes of terminals out.
fn without_codes(line: &[u8]) -> Cow<'_, [u8]> {
    if memchr::memchr(0x1b, line).is_none() {
        return Cow::Borrowed(line);
    }
    let mut out = Vec::with_capacity(line.len());
    let mut at = 0;
    while at < line.len() {
        let byte = line[at];
        at += 1;
        if byte != 0x1b {
            out.push(byte);
            continue;
        }
        match line.get(at) {
            Some(b'[') => {
                at += 1;
                while at < line.len() && !(0x40..=0x7e).contains(&line[at]) {
                    at += 1;
                }
                at += 1;
            }
            Some(b']') => {
                at += 1;
                while at < line.len() && line[at] != 0x07 && line[at] != 0x1b {
                    at += 1;
                }
                at += match line.get(at) {
                    Some(0x1b) => 2,
                    _ => 1,
                };
            }
            // One that says nothing known is shown.
            _ => out.push(byte),
        }
    }
    Cow::Owned(out)
}

/// Text for the screen: control characters other than a tab are written out.
fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\t' => out.push(c),
            c if c.is_control() => {
                let _ = std::fmt::Write::write_fmt(&mut out, format_args!("\\x{:02x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out
}

fn screen(line: &[u8]) -> String {
    let line = line.strip_suffix(b"\r").unwrap_or(line);
    plain(&String::from_utf8_lossy(&without_codes(line)))
}

fn level_of_proto(level: Level) -> LogLevel {
    match level {
        Level::Error => LogLevel::Error,
        Level::Warning => LogLevel::Warning,
        Level::Info => LogLevel::Info,
        Level::Debug => LogLevel::Debug,
        Level::Other => LogLevel::Other,
    }
}

fn code_of(level: LogLevel) -> u8 {
    match level {
        LogLevel::Error => 1,
        LogLevel::Warning => 2,
        LogLevel::Info => 3,
        LogLevel::Debug => 4,
        LogLevel::Other => 5,
    }
}

fn level_from(code: u8) -> LogLevel {
    match code {
        1 => LogLevel::Error,
        2 => LogLevel::Warning,
        3 => LogLevel::Info,
        4 => LogLevel::Debug,
        _ => LogLevel::Other,
    }
}

/// The entry in force: what a line without a time belongs to.
#[derive(Clone, Copy)]
struct Entry {
    /// Milliseconds of the clock as written, or `NONE`.
    at: i64,
    level: LogLevel,
}

impl Default for Entry {
    fn default() -> Self {
        Entry {
            at: NONE,
            level: LogLevel::Other,
        }
    }
}

/// What one line says.
struct Said {
    /// Its own time, or `NONE`.
    at: i64,
    /// The level it names itself.
    level: LogLevel,
    /// It belongs to the entry before.
    more: bool,
    time: Option<&'static str>,
    level_source: Option<&'static str>,
    json: bool,
}

impl Said {
    /// The time and level it is filtered and counted by.
    fn entry(&self, entry: Entry) -> Entry {
        match self.more {
            true => entry,
            false => Entry {
                at: self.at,
                level: self.level,
            },
        }
    }
}

#[derive(Deserialize)]
struct JsonHead {
    level: Option<Value>,
    severity: Option<Value>,
    time: Option<Value>,
    timestamp: Option<Value>,
    ts: Option<Value>,
    #[serde(rename = "@timestamp")]
    at_timestamp: Option<Value>,
}

fn json_time(value: &Value, now: DateTime<Utc>) -> Option<(i64, &'static str)> {
    if let Some(text) = value.as_str() {
        return written_time(text.as_bytes(), now).map(|(t, kind)| (t.timestamp_millis(), kind));
    }
    let number = value.as_f64()?;
    // Seconds or milliseconds since 1970, between 2000 and 2100.
    let millis = match number {
        n if (946_684_800.0..4_102_444_800.0).contains(&n) => n * 1000.0,
        n => n,
    };
    (946_684_800_000.0..4_102_444_800_000.0)
        .contains(&millis)
        .then_some((millis as i64, "epoch"))
}

/// Reads a line and moves the entry in force on. `length` is that of the whole line.
fn classify(head: &[u8], length: u64, entry: &mut Entry, now: DateTime<Utc>) -> Said {
    let line = without_codes(&head[..head.len().min(SHOWN)]);
    let line = line.strip_suffix(b"\r").unwrap_or(&line);
    let looked = &line[..line.len().min(LOOKED)];
    let json = (line.first() == Some(&b'{') && length <= SHOWN as u64)
        .then(|| serde_json::from_slice::<JsonHead>(line).ok())
        .flatten();
    let indented = matches!(line.first(), Some(b' ' | b'\t')) && entry.at != NONE;
    let time = match &json {
        Some(json) => [&json.time, &json.timestamp, &json.ts, &json.at_timestamp]
            .into_iter()
            .flatten()
            .find_map(|value| json_time(value, now)),
        None if indented => None,
        None => written_time(looked, now).map(|(t, kind)| (t.timestamp_millis(), kind)),
    };
    let field = json
        .as_ref()
        .and_then(|j| j.level.as_ref().or(j.severity.as_ref()))
        .and_then(field_level);
    let (level, level_source) = match field {
        Some(level) => (level_of_proto(level), Some("field")),
        None => {
            let level = level_of_proto(level_of(looked));
            (level, (level != LogLevel::Other).then_some("word"))
        }
    };
    let said = Said {
        at: time.map_or(NONE, |t| t.0),
        level,
        more: time.is_none() && json.is_none() && entry.at != NONE,
        time: time.map(|t| t.1),
        level_source,
        json: json.is_some(),
    };
    *entry = said.entry(*entry);
    said
}

fn time(at: i64) -> Option<DateTime<Utc>> {
    (at != NONE)
        .then(|| DateTime::from_timestamp_millis(at))
        .flatten()
}

/// Lines over time, in at most 600 slices.
#[derive(Clone)]
struct Histogram {
    seconds: i64,
    /// The number of the first slice, counted from 1970.
    first: i64,
    counts: VecDeque<[u64; 3]>,
}

impl Default for Histogram {
    fn default() -> Self {
        Histogram {
            seconds: 1,
            first: 0,
            counts: VecDeque::new(),
        }
    }
}

impl Histogram {
    /// The next size of a slice; each is divided by the one before.
    fn coarser(seconds: i64) -> i64 {
        const STEPS: [i64; 13] = [
            1, 5, 10, 30, 60, 300, 600, 1800, 3600, 10800, 21600, 43200, 86400,
        ];
        match STEPS.iter().find(|&&step| step > seconds) {
            Some(&step) => step,
            None => seconds * 2,
        }
    }

    fn coarsen(&mut self) {
        let seconds = Self::coarser(self.seconds);
        let slot = |old: i64| (old * self.seconds).div_euclid(seconds);
        let first = slot(self.first);
        let mut counts: VecDeque<[u64; 3]> = VecDeque::new();
        for (n, count) in self.counts.iter().enumerate() {
            let at = (slot(self.first + n as i64) - first) as usize;
            if at == counts.len() {
                counts.push_back([0; 3]);
            }
            for (sum, more) in counts[at].iter_mut().zip(count) {
                *sum += more;
            }
        }
        (self.seconds, self.first, self.counts) = (seconds, first, counts);
    }

    /// `level` is the one the line names itself.
    fn add(&mut self, at: i64, level: LogLevel) {
        if at == NONE {
            return;
        }
        let second = at.div_euclid(1000);
        let slot = loop {
            let slot = second.div_euclid(self.seconds);
            if self.counts.is_empty() {
                self.first = slot;
            }
            let low = self.first.min(slot);
            let high = (self.first + self.counts.len() as i64 - 1).max(slot);
            if high - low < SLICES {
                break slot;
            }
            self.coarsen();
        };
        while slot < self.first {
            self.counts.push_front([0; 3]);
            self.first -= 1;
        }
        let at = (slot - self.first) as usize;
        if at >= self.counts.len() {
            self.counts.resize(at + 1, [0; 3]);
        }
        let count = &mut self.counts[at];
        count[0] += 1;
        match level {
            LogLevel::Error => count[1] += 1,
            LogLevel::Warning => count[2] += 1,
            _ => {}
        }
    }

    fn buckets(&self) -> Option<LogBuckets> {
        (!self.counts.is_empty()).then(|| LogBuckets {
            start: time(self.first * self.seconds * 1000).unwrap_or_default(),
            seconds: self.seconds as u64,
            counts: self.counts.iter().copied().collect(),
        })
    }
}

struct Block {
    offset: u64,
    /// The entry in force before its first line.
    entry: Entry,
    /// The latest time up to its end.
    latest: i64,
}

/// The last line while it has no end.
#[derive(Clone, Copy)]
struct Tail {
    start: u64,
    len: u64,
    at: i64,
    /// The time it is counted by.
    entry_at: i64,
    level: LogLevel,
}

#[derive(Default)]
struct Index {
    blocks: Vec<Block>,
    /// Lines with an end.
    lines: u64,
    entry: Entry,
    latest: Option<i64>,
    earliest: Option<i64>,
    /// The long lines: where each begins and how long it is.
    long: BTreeMap<u64, u64>,
    histogram: Histogram,
    format: LogFormat,
    tail: Option<Tail>,
}

impl Index {
    fn push(&mut self, start: u64, len: u64, head: &[u8], now: DateTime<Utc>) {
        if self.lines.is_multiple_of(EVERY) {
            self.blocks.push(Block {
                offset: start,
                entry: self.entry,
                latest: self.latest.unwrap_or(NONE),
            });
        }
        let said = classify(head, len - 1, &mut self.entry, now);
        self.lines += 1;
        if len > LONG {
            self.long.insert(start, len);
        }
        if said.at != NONE {
            self.latest = Some(self.latest.map_or(said.at, |t| t.max(said.at)));
            self.earliest = Some(self.earliest.map_or(said.at, |t| t.min(said.at)));
            if let Some(block) = self.blocks.last_mut() {
                block.latest = self.latest.unwrap_or(NONE);
            }
        }
        self.histogram.add(
            self.entry.at,
            match said.more {
                true => LogLevel::Other,
                false => said.level,
            },
        );
        self.format.json |= said.json;
        if self.format.time.is_none() {
            self.format.time = said.time.map(Into::into);
        }
        if self.format.level.is_none() {
            self.format.level = said.level_source.map(Into::into);
        }
    }

    fn total(&self) -> u64 {
        self.lines + u64::from(self.tail.is_some())
    }
}

/// A match.
#[derive(Clone, Copy)]
struct Hit {
    line: u64,
    offset: u64,
    /// The time and level of its entry.
    at: i64,
    level: u8,
    more: bool,
}

/// What a filter has found.
struct View {
    id: String,
    hits: Vec<Hit>,
    /// The match of the last line while it has no end.
    tail: Option<(Hit, u64)>,
    found: u64,
    bytes: u64,
    searched: u64,
    histogram: Histogram,
    done: bool,
}

impl View {
    fn new(id: &str) -> View {
        View {
            id: id.into(),
            hits: Vec::new(),
            tail: None,
            found: 0,
            bytes: 0,
            searched: 0,
            histogram: Histogram::default(),
            done: false,
        }
    }

    fn add(&mut self, hit: Hit, len: u64) {
        self.found += 1;
        self.bytes += len;
        let level = match hit.more {
            true => LogLevel::Other,
            false => level_from(hit.level),
        };
        self.histogram.add(hit.at, level);
        if (self.hits.len() as u64) < MATCHES {
            self.hits.push(hit);
        }
    }

    /// The matches that can be looked at.
    fn kept(&self) -> u64 {
        let tail = self.tail.is_some() && (self.hits.len() as u64) < MATCHES;
        self.hits.len() as u64 + u64::from(tail)
    }

    /// The match of that number, from 1.
    fn hit(&self, n: u64) -> Option<Hit> {
        match self.hits.get(n.checked_sub(1)? as usize) {
            Some(hit) => Some(*hit),
            None => (n <= self.kept()).then(|| self.tail.map(|t| t.0))?,
        }
    }

    fn answer(&self) -> LogFilter {
        let tail = self.tail.map_or((0, 0), |t| (1, t.1));
        let found = self.found + tail.0;
        let mut histogram = self.histogram.clone();
        if let Some((hit, _)) = self.tail {
            histogram.add(hit.at, level_from(hit.level));
        }
        LogFilter {
            filter_id: self.id.clone(),
            state: match (self.done, found > MATCHES) {
                (false, _) => LogFilterState::Searching,
                (true, true) => LogFilterState::TooMany,
                (true, false) => LogFilterState::Ready,
            },
            matches: found,
            matched_bytes: self.bytes + tail.1,
            searched_bytes: self.searched,
            buckets: histogram.buckets(),
        }
    }
}

/// A filter as it was asked.
struct Query {
    id: String,
    words: Vec<Regex>,
    pattern: Option<Regex>,
    levels: Vec<LogLevel>,
    from: i64,
    to: i64,
}

impl Query {
    fn compile(id: &str, ask: &LogsFilter) -> Result<Query, Refusal> {
        let build = |pattern: &str, any_case: bool| {
            RegexBuilder::new(pattern)
                .case_insensitive(any_case)
                .build()
                .map_err(|e| refused(e.to_string()))
        };
        let pattern = match ask.pattern.as_deref().filter(|p| !p.is_empty()) {
            Some(p) if p.chars().count() > PATTERN => {
                return Err(refused("a pattern is at most 1000 characters"))
            }
            Some(p) => Some(build(p, false)?),
            None => None,
        };
        let words = ask.words.as_deref().unwrap_or_default();
        if words.chars().count() > PATTERN {
            return Err(refused("the words are at most 1000 characters"));
        }
        Ok(Query {
            id: id.into(),
            words: words
                .split_whitespace()
                .map(|word| build(&regex::escape(word), true))
                .collect::<Result<_, _>>()?,
            pattern,
            levels: ask.levels.clone(),
            from: ask.from.map_or(NONE, |t| t.timestamp_millis()),
            to: ask.to.map_or(i64::MAX, |t| t.timestamp_millis()),
        })
    }

    fn matches(&self, head: &[u8], entry: Entry) -> bool {
        if !self.levels.is_empty() && !self.levels.contains(&entry.level) {
            return false;
        }
        let timed = self.from != NONE || self.to != i64::MAX;
        if timed && (entry.at == NONE || entry.at < self.from || entry.at > self.to) {
            return false;
        }
        if self.words.is_empty() && self.pattern.is_none() {
            return true;
        }
        let line = without_codes(head);
        let line = line.strip_suffix(b"\r").unwrap_or(&line);
        self.words.iter().all(|w| w.is_match(line))
            && self.pattern.as_ref().is_none_or(|p| p.is_match(line))
    }
}

struct State {
    file: Arc<File>,
    bytes: u64,
    read: u64,
    phase: LogState,
    index: Index,
    /// Grows when the file is read anew.
    generation: u64,
    growing: bool,
    notes: Vec<String>,
    view: Option<View>,
    /// The filter the thread has not taken yet.
    asked: Option<Query>,
}

struct Log {
    path: String,
    id: String,
    /// Where the unpacked copy of a `.gz` is.
    cache: Option<PathBuf>,
    state: Mutex<State>,
    wake: Condvar,
    stop: AtomicBool,
    used: Mutex<Instant>,
}

impl Log {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn stopped(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }

    fn end(&self) {
        self.stop.store(true, Ordering::SeqCst);
        self.wake.notify_all();
        if let Some(cache) = &self.cache {
            let _ = std::fs::remove_file(cache);
        }
    }

    fn answer(&self, state: &State) -> LogFile {
        let index = &state.index;
        let mut histogram = index.histogram.clone();
        let (mut from, mut to) = (index.earliest, index.latest);
        if let Some(tail) = index.tail {
            histogram.add(tail.entry_at, tail.level);
            if tail.at != NONE {
                from = Some(from.map_or(tail.at, |t| t.min(tail.at)));
                to = Some(to.map_or(tail.at, |t| t.max(tail.at)));
            }
        }
        LogFile {
            id: self.id.clone(),
            path: self.path.clone(),
            host: None,
            bytes: state.bytes,
            read_bytes: state.read,
            state: state.phase,
            lines: index.total(),
            from: from.and_then(time),
            to: to.and_then(time),
            format: index.format.clone(),
            buckets: histogram.buckets(),
            growing: state.growing,
            notes: state.notes.clone(),
        }
    }
}

/// What the thread of a log holds.
struct Worker {
    log: Arc<Log>,
    /// The file that is read: the log, or its unpacked copy.
    source: PathBuf,
    identity: (u64, u64),
    head: Vec<u8>,
    /// The last bytes that were read: they end where `lines` goes on.
    last: Vec<u8>,
    lines: Splitter,
    search: Option<Search>,
    now: DateTime<Utc>,
    looked: Instant,
}

/// Where the search of a filter is.
struct Search {
    query: Query,
    lines: Splitter,
    count: u64,
    entry: Entry,
}

impl Search {
    fn new(query: Query) -> Search {
        Search {
            query,
            lines: Splitter::new(0, SEARCHED),
            count: 0,
            entry: Entry::default(),
        }
    }
}

fn identity(file: &File) -> (u64, u64) {
    file.metadata().map_or((0, 0), |m| (m.dev(), m.ino()))
}

fn is_text(file: &File) -> std::io::Result<bool> {
    Ok(!read_at(file, 0, 8 * 1024)?.contains(&0))
}

/// Unpacks a `.gz` into the cache; `seen` hears how much of it was read.
fn unpack(log: &Log, to: &Path, seen: impl Fn(u64)) -> Result<(), String> {
    struct Counted<R>(R, u64);
    impl<R: Read> Read for Counted<R> {
        fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
            let n = self.0.read(out)?;
            self.1 += n as u64;
            Ok(n)
        }
    }
    let said = |e: std::io::Error| format!("it cannot be unpacked: {e}");
    let from = Counted(File::open(&log.path).map_err(said)?, 0);
    let mut from = flate2::read::MultiGzDecoder::new(from);
    let mut out = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(to)
        .map_err(said)?;
    let mut part = vec![0; CHUNK];
    let mut written = 0u64;
    loop {
        // Looked at after the file is made: a close that came before it found nothing.
        if log.stopped() {
            let _ = std::fs::remove_file(to);
            return Err("closed".into());
        }
        let n = from.read(&mut part).map_err(said)?;
        if n == 0 {
            return Ok(());
        }
        written += n as u64;
        if written > UNPACKED {
            let _ = std::fs::remove_file(to);
            return Err("It is larger than 2 GB unpacked: unpack it first.".into());
        }
        out.write_all(&part[..n]).map_err(said)?;
        seen(from.get_ref().1);
    }
}

impl Worker {
    fn run(mut self) {
        if let Some(cache) = self.log.cache.clone() {
            let log = self.log.clone();
            let unpacked = unpack(&log, &cache, |read| log.state().read = read).and_then(|()| {
                let file = File::open(&cache).map_err(|e| e.to_string())?;
                match is_text(&file) {
                    Ok(true) => Ok(file),
                    _ => Err("It is not a text file.".into()),
                }
            });
            let mut state = self.log.state();
            match unpacked {
                Ok(file) => {
                    state.bytes = file.metadata().map_or(0, |m| m.len());
                    state.read = 0;
                    self.identity = identity(&file);
                    state.file = Arc::new(file);
                    self.source = cache;
                }
                Err(why) => {
                    state.phase = LogState::Failed;
                    state.notes.push(why);
                    return;
                }
            }
        }
        while !self.log.stopped() {
            self.take_filter();
            let indexed = self.index_step();
            let searched = self.search_step();
            match indexed.and_then(|a| Ok(a | searched?)) {
                Ok(true) => {}
                Ok(false) => {
                    let state = self.log.state();
                    if state.asked.is_none() && !self.log.stopped() {
                        let _ = self
                            .log
                            .wake
                            .wait_timeout(state, Duration::from_millis(200));
                    }
                }
                Err(e) => {
                    let mut state = self.log.state();
                    state.phase = LogState::Failed;
                    state.notes.push(format!("it cannot be read: {e}"));
                    return;
                }
            }
            if self.looked.elapsed() >= GROWTH {
                self.look();
            }
        }
    }

    fn take_filter(&mut self) {
        if let Some(query) = self.log.state().asked.take() {
            self.search = Some(Search::new(query));
        }
    }

    fn index_step(&mut self) -> std::io::Result<bool> {
        let (file, bytes) = {
            let state = self.log.state();
            (state.file.clone(), state.bytes)
        };
        let position = self.lines.position();
        let part = match position < bytes {
            true => read_at(&file, position, CHUNK.min((bytes - position) as usize))?,
            false => Vec::new(),
        };
        let mut state = self.log.state();
        if part.is_empty() {
            if state.phase != LogState::Reading {
                return Ok(false);
            }
            // A file that ends early is looked at again soon.
            state.bytes = position;
        }
        if !part.is_empty() {
            self.last
                .extend_from_slice(&part[part.len().saturating_sub(HEAD)..]);
            self.last.drain(..self.last.len().saturating_sub(HEAD));
            state.index.tail = None;
            let (index, now) = (&mut state.index, self.now);
            self.lines.feed(&part, |start, len, head| {
                index.push(start, len, head, now);
                true
            });
            state.read = self.lines.position();
        }
        if self.lines.position() >= state.bytes {
            if self.lines.len > 0 {
                let mut entry = state.index.entry;
                let said = classify(&self.lines.head, self.lines.len, &mut entry, self.now);
                state.index.tail = Some(Tail {
                    start: self.lines.start,
                    len: self.lines.len,
                    at: said.at,
                    entry_at: entry.at,
                    level: match said.more {
                        true => LogLevel::Other,
                        false => said.level,
                    },
                });
                state.index.format.json |= said.json;
                if state.index.format.time.is_none() {
                    state.index.format.time = said.time.map(Into::into);
                }
                if state.index.format.level.is_none() {
                    state.index.format.level = said.level_source.map(Into::into);
                }
            }
            state.phase = LogState::Ready;
        }
        Ok(!part.is_empty())
    }

    fn search_step(&mut self) -> std::io::Result<bool> {
        let Some(search) = &mut self.search else {
            return Ok(false);
        };
        let (file, read, ready) = {
            let state = self.log.state();
            let ready = state.phase == LogState::Ready && state.read >= state.bytes;
            (state.file.clone(), state.read, ready)
        };
        let position = search.lines.position();
        if position < read {
            let part = read_at(&file, position, CHUNK.min((read - position) as usize))?;
            let mut hits = Vec::new();
            let now = self.now;
            let (query, count, entry) = (&search.query, &mut search.count, &mut search.entry);
            search.lines.feed(&part, |offset, len, head| {
                let said = classify(head, len - 1, entry, now);
                *count += 1;
                if query.matches(head, *entry) {
                    hits.push((
                        Hit {
                            line: *count,
                            offset,
                            at: entry.at,
                            level: code_of(entry.level),
                            more: said.more,
                        },
                        len,
                    ));
                }
                true
            });
            let mut state = self.log.state();
            if let Some(view) = state.view.as_mut().filter(|v| v.id == search.query.id) {
                view.tail = None;
                for (hit, len) in hits {
                    view.add(hit, len);
                }
                view.searched = search.lines.position();
            }
            return Ok(!part.is_empty());
        }
        if ready {
            let lines = &search.lines;
            let tail = (lines.len > 0).then(|| {
                let mut entry = search.entry;
                let said = classify(&lines.head, lines.len, &mut entry, self.now);
                let hit = Hit {
                    line: search.count + 1,
                    offset: lines.start,
                    at: entry.at,
                    level: code_of(entry.level),
                    more: said.more,
                };
                search
                    .query
                    .matches(&lines.head, entry)
                    .then_some((hit, lines.len))
            });
            let mut state = self.log.state();
            if let Some(view) = state.view.as_mut().filter(|v| v.id == search.query.id) {
                view.tail = tail.flatten();
                view.done = true;
            }
        }
        Ok(false)
    }

    /// Looks for new lines, and for another file at that path.
    fn look(&mut self) {
        self.looked = Instant::now();
        // An unpacked copy does not change.
        if self.log.cache.is_some() {
            return;
        }
        let Ok(file) = File::open(&self.source) else {
            return;
        };
        let Ok(meta) = file.metadata() else { return };
        let head = read_at(&file, 0, HEAD).unwrap_or_default();
        let mut state = self.log.state();
        // A file that was emptied and filled again, as logrotate's copytruncate does, is the
        // same file: it is shorter than it was, or says something else where it was read.
        let end = self.lines.position() - self.last.len() as u64;
        let same = identity(&file) == self.identity
            && meta.len() >= state.bytes
            && head.starts_with(&self.head)
            && read_at(&file, end, self.last.len()).is_ok_and(|now| now == self.last);
        if same {
            self.head = head;
            if meta.len() > state.bytes {
                state.bytes = meta.len();
                state.growing = true;
            }
            return;
        }
        self.identity = identity(&file);
        self.head = head;
        self.last.clear();
        self.lines = Splitter::new(0, SHOWN);
        state.file = Arc::new(file);
        state.bytes = meta.len();
        state.read = 0;
        state.phase = LogState::Reading;
        state.index = Index::default();
        state.generation += 1;
        state.growing = false;
        if !state.notes.iter().any(|n| n == READ_ANEW) {
            state.notes.push(READ_ANEW.into());
        }
        if let Some(search) = self.search.take() {
            if let Some(view) = &mut state.view {
                *view = View::new(&view.id);
            }
            self.search = Some(Search::new(search.query));
        }
    }
}

/// Lines of an open file, from a place on, without reading the long ones through.
struct Lines {
    file: Arc<File>,
    long: BTreeMap<u64, u64>,
    end: u64,
    /// The start and length of a long last line that has no end.
    endless: Option<(u64, u64)>,
}

impl Lines {
    fn of(state: &State) -> Lines {
        Lines {
            file: state.file.clone(),
            long: state.index.long.clone(),
            end: state.read,
            endless: state
                .index
                .tail
                .filter(|t| t.len > LONG)
                .map(|t| (t.start, t.len)),
        }
    }

    /// Calls `line` with the start, length, beginning and whether it has an end, until it
    /// answers false.
    fn walk(
        &self,
        from: u64,
        mut line: impl FnMut(u64, u64, &[u8], bool) -> bool,
    ) -> std::io::Result<()> {
        let mut lines = Splitter::new(from, SHOWN);
        loop {
            if let Some((_, len)) = self.endless.filter(|e| e.0 == lines.start) {
                let head = read_at(&self.file, lines.start, SHOWN)?;
                line(lines.start, len, &head, false);
                return Ok(());
            }
            if let Some(&len) = self.long.get(&lines.start) {
                let head = read_at(&self.file, lines.start, SHOWN)?;
                if !line(lines.start, len, &head, true) {
                    return Ok(());
                }
                lines = Splitter::new(lines.start + len, SHOWN);
                continue;
            }
            let position = lines.position();
            let part = match position < self.end {
                true => read_at(
                    &self.file,
                    position,
                    SMALL.min((self.end - position) as usize),
                )?,
                false => Vec::new(),
            };
            if part.is_empty() {
                if lines.len > 0 {
                    line(lines.start, lines.len, &lines.head, false);
                }
                return Ok(());
            }
            // A line that was noted as long is left to the branches above.
            let reach = position + 1..position + part.len() as u64;
            let noted = self.long.range(reach.clone()).next().map(|l| *l.0);
            let noted = noted.or(self.endless.map(|e| e.0).filter(|at| reach.contains(at)));
            let part = match noted {
                Some(start) => &part[..(start - position) as usize],
                None => &part[..],
            };
            if !lines.feed(part, |start, len, head| line(start, len, head, true)) {
                return Ok(());
            }
        }
    }

    /// The length of the line that begins at `offset`, its end included.
    fn length(&self, offset: u64) -> std::io::Result<u64> {
        if let Some(&len) = self.long.get(&offset) {
            return Ok(len);
        }
        if let Some((_, len)) = self.endless.filter(|e| e.0 == offset) {
            return Ok(len);
        }
        let mut position = offset;
        while position < self.end {
            let part = read_at(
                &self.file,
                position,
                SMALL.min((self.end - position) as usize),
            )?;
            if part.is_empty() {
                break;
            }
            if let Some(end) = memchr::memchr(b'\n', &part) {
                return Ok(position + end as u64 + 1 - offset);
            }
            position += part.len() as u64;
        }
        Ok(position - offset)
    }
}

/// The message and all fields of a JSON line.
fn json_fields(head: &[u8]) -> Option<(Option<String>, Map<String, Value>)> {
    fn clean(value: &mut Value) {
        match value {
            Value::String(text) => *text = screen_text(text),
            Value::Array(all) => all.iter_mut().for_each(clean),
            Value::Object(all) => all.values_mut().for_each(clean),
            _ => {}
        }
    }
    // A new line or a tab inside a field is the field's own.
    fn screen_text(text: &str) -> String {
        let text = without_codes(text.as_bytes());
        String::from_utf8_lossy(&text).into_owned()
    }
    if head.first() != Some(&b'{') {
        return None;
    }
    let mut fields: Map<String, Value> = serde_json::from_slice(head).ok()?;
    fields.values_mut().for_each(clean);
    let message = ["message", "msg", "log", "event"]
        .iter()
        .find_map(|name| fields.get(*name)?.as_str())
        .map(plain);
    Some((message, fields))
}

/// A line as it is shown. `length` is without its end.
fn shown(n: u64, head: &[u8], length: u64, said: &Said) -> LogLine {
    let cut = (length > SHOWN as u64).then_some(length);
    let mut head = head;
    if cut.is_some() {
        // Not in the middle of a character.
        if let Err(e) = std::str::from_utf8(head) {
            if e.error_len().is_none() {
                head = &head[..e.valid_up_to()];
            }
        }
    }
    let json = cut.is_none().then(|| json_fields(head)).flatten();
    let (text, fields) = match json {
        Some((message, fields)) => (message.unwrap_or_else(|| screen(head)), Some(fields)),
        None => (screen(head), None),
    };
    LogLine {
        n,
        at: time(said.at),
        level: Some(match said.more {
            true => LogLevel::Other,
            false => said.level,
        }),
        text,
        cut,
        more: said.more,
        fields,
    }
}

/// The logs that are open on this computer.
#[derive(Default)]
pub struct Logs {
    open: Mutex<HashMap<String, Arc<Log>>>,
}

impl Drop for Logs {
    fn drop(&mut self) {
        let open = self.open.get_mut().unwrap_or_else(|e| e.into_inner());
        for log in open.values() {
            log.end();
        }
    }
}

impl Logs {
    fn all(&self) -> MutexGuard<'_, HashMap<String, Arc<Log>>> {
        self.open.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The log, which is looked at now.
    fn looked_at(&self, id: &str) -> Result<Arc<Log>, Refusal> {
        let log = self.all().get(id).cloned().ok_or_else(no_log)?;
        *log.used.lock().unwrap_or_else(|e| e.into_inner()) = Instant::now();
        Ok(log)
    }

    /// Opens a log under an id the caller chose, and starts to read it.
    pub fn open(&self, id: &str, path: &str, cache: &Path) -> Result<LogFile, Refusal> {
        let cannot = |e: std::io::Error| match e.kind() {
            std::io::ErrorKind::NotFound => Refusal::Missing("there is no such file".into()),
            _ => refused(format!("it cannot be read: {e}")),
        };
        if !Path::new(path).is_absolute() {
            return Err(refused("not a full path"));
        }
        // Looked at first: opening a pipe would wait for its writer.
        let meta = std::fs::metadata(path).map_err(cannot)?;
        if meta.is_dir() {
            return Err(refused("it is a folder"));
        }
        if !meta.is_file() {
            return Err(refused("not a file"));
        }
        let file = File::open(path).map_err(cannot)?;
        let head = read_at(&file, 0, HEAD).map_err(cannot)?;
        let packed = head.starts_with(&[0x1f, 0x8b]);
        if !packed && !is_text(&file).map_err(cannot)? {
            return Err(refused("not a text file"));
        }
        let cache = match packed {
            true => {
                let plain =
                    !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
                if !plain {
                    return Err(refused("not an id"));
                }
                std::fs::DirBuilder::new()
                    .recursive(true)
                    .mode(0o700)
                    .create(cache)
                    .map_err(cannot)?;
                Some(cache.join(id))
            }
            false => None,
        };
        self.close(id);
        let log = Arc::new(Log {
            path: path.into(),
            id: id.into(),
            cache,
            state: Mutex::new(State {
                file: Arc::new(file.try_clone().map_err(cannot)?),
                bytes: meta.len(),
                read: 0,
                phase: LogState::Reading,
                index: Index::default(),
                generation: 0,
                growing: false,
                notes: Vec::new(),
                view: None,
                asked: None,
            }),
            wake: Condvar::new(),
            stop: AtomicBool::new(false),
            used: Mutex::new(Instant::now()),
        });
        let worker = Worker {
            log: log.clone(),
            source: path.into(),
            identity: identity(&file),
            head,
            last: Vec::new(),
            lines: Splitter::new(0, SHOWN),
            search: None,
            now: Utc::now(),
            looked: Instant::now(),
        };
        let answer = log.answer(&log.state());
        std::thread::Builder::new()
            .name("log".into())
            .spawn(move || with_low_disk_priority(|| worker.run()))
            .map_err(cannot)?;
        let mut open = self.all();
        while open.len() >= OPEN {
            let oldest = open
                .values()
                .min_by_key(|l| *l.used.lock().unwrap_or_else(|e| e.into_inner()))
                .map(|l| l.id.clone());
            let Some(oldest) = oldest.and_then(|id| open.remove(&id)) else {
                break;
            };
            oldest.end();
        }
        open.insert(id.into(), log);
        Ok(answer)
    }

    /// The file and a filter as they are. It does not count as looking at the log.
    pub fn now(&self, id: &str, filter_id: Option<&str>) -> Result<LogNow, Refusal> {
        let log = self.all().get(id).cloned().ok_or_else(no_log)?;
        let state = log.state();
        let filter = state
            .view
            .as_ref()
            .filter(|v| Some(v.id.as_str()) == filter_id)
            .map(View::answer);
        Ok(LogNow {
            file: log.answer(&state),
            filter,
        })
    }

    pub fn lines(&self, ask: &LogsLines) -> Result<LogLines, Refusal> {
        let log = self.looked_at(&ask.id)?;
        let count = u64::from(ask.count.min(LINES));
        let from = ask.from_line.max(1);
        let now = Utc::now();
        let failed = |e: std::io::Error| refused(format!("it cannot be read: {e}"));
        let mut lines: Vec<LogLine> = Vec::new();
        let mut room = ANSWER - 1024;
        // False when the answer is full.
        let mut add = |line: LogLine| {
            let size = serde_json::to_vec(&line).map_or(0, |v| v.len()) + 1;
            if size > room && !lines.is_empty() {
                room = 0;
                return false;
            }
            room = room.saturating_sub(size);
            lines.push(line);
            true
        };
        let state = log.state();
        let reader = Lines::of(&state);
        let total = match &ask.filter_id {
            Some(filter_id) => {
                let view = state.view.as_ref().filter(|v| &v.id == filter_id);
                let view = view.ok_or_else(no_filter)?;
                let last = view.kept().min(from.saturating_add(count) - 1);
                let hits: Vec<Hit> = (from..=last).filter_map(|n| view.hit(n)).collect();
                let total = view.kept();
                drop(state);
                for hit in hits {
                    let mut found = None;
                    reader
                        .walk(hit.offset, |_, len, head, ended| {
                            found = Some((len - u64::from(ended), head.to_vec()));
                            false
                        })
                        .map_err(failed)?;
                    let Some((length, head)) = found else { break };
                    let mut entry = Entry::default();
                    let mut said = classify(&head, length, &mut entry, now);
                    said.more = hit.more;
                    said.at = if hit.more { NONE } else { hit.at };
                    said.level = level_from(hit.level);
                    if !add(shown(hit.line, &head, length, &said)) {
                        break;
                    }
                }
                total
            }
            None => {
                let total = state.index.total();
                let block = state.index.blocks.get(((from - 1) / EVERY) as usize);
                // The last line without an end can stand after the last block.
                let start = match block {
                    Some(block) => Some((block.offset, block.entry, (from - 1) / EVERY * EVERY)),
                    None => state.index.blocks.last().map(|block| {
                        let n = (state.index.blocks.len() as u64 - 1) * EVERY;
                        (block.offset, block.entry, n)
                    }),
                };
                drop(state);
                let (offset, mut entry, mut n) = start.unwrap_or((0, Entry::default(), 0));
                let last = total.min(from.saturating_add(count) - 1);
                if from <= last {
                    reader
                        .walk(offset, |_, len, head, ended| {
                            n += 1;
                            let length = len - u64::from(ended);
                            let said = classify(head, length, &mut entry, now);
                            let fits = n < from || add(shown(n, head, length, &said));
                            fits && n < last
                        })
                        .map_err(failed)?;
                }
                total
            }
        };
        Ok(LogLines {
            lines,
            first: from,
            total: Some(total),
        })
    }

    pub fn filter(&self, filter_id: &str, ask: &LogsFilter) -> Result<LogFilter, Refusal> {
        let log = self.looked_at(&ask.id)?;
        let query = Query::compile(filter_id, ask)?;
        let mut state = log.state();
        let view = View::new(filter_id);
        let answer = view.answer();
        state.view = Some(view);
        state.asked = Some(query);
        drop(state);
        log.wake.notify_all();
        Ok(answer)
    }

    pub fn at(&self, ask: &LogsAt) -> Result<LogPlace, Refusal> {
        let log = self.looked_at(&ask.id)?;
        let target = ask.time.timestamp_millis();
        let state = log.state();
        if let Some(filter_id) = &ask.filter_id {
            let view = state.view.as_ref().filter(|v| &v.id == filter_id);
            let view = view.ok_or_else(no_filter)?;
            let found = view.hits.iter().position(|h| h.at >= target);
            let line = found.map_or(view.kept(), |n| n as u64 + 1);
            return Ok(LogPlace { line });
        }
        let index = &state.index;
        let total = index.total();
        let at = index.blocks.partition_point(|b| b.latest < target);
        let Some(block) = index.blocks.get(at) else {
            return Ok(LogPlace { line: total });
        };
        let (offset, mut entry, mut n) = (block.offset, block.entry, at as u64 * EVERY);
        let reader = Lines::of(&state);
        drop(state);
        let now = Utc::now();
        let mut line = total;
        reader
            .walk(offset, |_, len, head, ended| {
                n += 1;
                let said = classify(head, len - u64::from(ended), &mut entry, now);
                let reached = said.at != NONE && said.at >= target;
                if reached {
                    line = n;
                }
                !reached
            })
            .map_err(|e| refused(format!("it cannot be read: {e}")))?;
        Ok(LogPlace { line })
    }

    /// The next part, of at most `max` bytes, of what is given to an agent: whole lines of the
    /// file as they are.
    pub fn part(
        &self,
        id: &str,
        selection: &Selection,
        cursor: Option<Cursor>,
        max: usize,
    ) -> Result<Part, Refusal> {
        let log = self.looked_at(id)?;
        let failed = |e: std::io::Error| refused(format!("it cannot be read: {e}"));
        let state = log.state();
        let view = match &selection.filter_id {
            Some(filter_id) => {
                let view = state.view.as_ref().filter(|v| &v.id == filter_id);
                Some(view.ok_or_else(no_filter)?)
            }
            None => None,
        };
        let reader = Lines::of(&state);
        let generation = state.generation;
        let total = view.map_or(state.index.total(), View::kept);
        let mut cursor = match cursor {
            Some(cursor) if cursor.generation != generation => {
                return Err(refused("the file was replaced meanwhile"))
            }
            Some(cursor) => cursor,
            None => {
                let item = selection.from_line.unwrap_or(1).max(1);
                let last = selection.to_line.unwrap_or(total).min(total);
                if item > last {
                    return Err(refused("there are no lines to give"));
                }
                let offset = match view {
                    Some(view) => view.hit(item).map_or(0, |h| h.offset),
                    None => {
                        let block = ((item - 1) / EVERY) as usize;
                        let found = state.index.blocks.get(block);
                        let (block, mut offset) = match found {
                            Some(found) => (block as u64, found.offset),
                            None => {
                                let last = state.index.blocks.len().saturating_sub(1);
                                let offset = state.index.blocks.get(last).map_or(0, |b| b.offset);
                                (last as u64, offset)
                            }
                        };
                        for _ in block * EVERY + 1..item {
                            offset += reader.length(offset).map_err(failed)?;
                        }
                        offset
                    }
                };
                let cut = selection.to_line.is_none()
                    && view.is_some_and(|v| v.answer().matches > MATCHES);
                Cursor {
                    item,
                    last,
                    offset,
                    inside: 0,
                    written: 0,
                    generation,
                    cut,
                }
            }
        };
        // The places of the matches that this part can reach.
        let offsets: HashMap<u64, u64> = view.map_or_else(HashMap::new, |view| {
            let until = cursor.last.min(cursor.item.saturating_add(max as u64));
            (cursor.item..=until)
                .filter_map(|n| Some((n, view.hit(n)?.offset)))
                .collect()
        });
        let filtered = view.is_some();
        drop(state);
        let mut data = Vec::new();
        let mut done = false;
        while data.len() < max && !done {
            if filtered {
                match offsets.get(&cursor.item) {
                    Some(&offset) => cursor.offset = offset,
                    None => break,
                }
            }
            let length = reader.length(cursor.offset).map_err(failed)?;
            let mut wanted = length;
            if cursor.written - cursor.inside + length > GIVEN {
                cursor.cut = true;
                // Whole lines; of a first line that is longer than all, its beginning.
                match cursor.written - cursor.inside {
                    0 => wanted = GIVEN,
                    _ => {
                        done = true;
                        continue;
                    }
                }
            }
            let take = (wanted - cursor.inside).min((max - data.len()) as u64);
            let part = read_at(&reader.file, cursor.offset + cursor.inside, take as usize)
                .map_err(failed)?;
            if (part.len() as u64) < take {
                return Err(refused("the file became shorter meanwhile"));
            }
            data.extend_from_slice(&part);
            cursor.inside += take;
            cursor.written += take;
            if cursor.inside == wanted {
                done = cursor.item == cursor.last || wanted < length;
                cursor.item += 1;
                cursor.offset += length;
                cursor.inside = 0;
            }
        }
        Ok(Part {
            data,
            cut: cursor.cut,
            next: (!done).then_some(cursor),
        })
    }

    pub fn close(&self, id: &str) {
        let log = self.all().remove(id);
        if let Some(log) = log {
            log.end();
        }
    }

    /// Removes what unpacked copies an earlier run left.
    pub fn clear_cache(cache: &Path) {
        let _ = std::fs::remove_dir_all(cache);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The index of a file of more than 4 GB, without the file.
    #[test]
    fn places_past_4_gb_are_kept() {
        const FAR: u64 = 4_400_000_000;
        let now = Utc::now();
        let mut index = Index::default();
        let mut start = 0;
        for n in 0..2 * EVERY {
            // One line is longer than 4 GB.
            let len = if n == 10 { FAR } else { 8 };
            index.push(start, len, b"a line", now);
            start += len;
        }
        assert_eq!(index.blocks[1].offset, FAR + (EVERY - 1) * 8);
        assert_eq!(index.long.values().copied().collect::<Vec<_>>(), [FAR]);
        let mut lines = Splitter::new(FAR, SHOWN);
        let mut found = Vec::new();
        lines.feed(b"one\ntwo\n", |start, len, _| {
            found.push((start, len));
            true
        });
        assert_eq!(found, [(FAR, 4), (FAR + 4, 4)]);
    }
}
