//! The reader for big logs (docs/api.md, "Logs"), shared by Core and the Runner.
//!
//! One thread per open log reads the file once, then searches it for the filter and looks for
//! new lines. Of a file it keeps in memory only the place of every 256th line and the counts over
//! time; the lines themselves are read again from the file when they are asked for. Nothing of a
//! log is written anywhere, but the unpacked copy of a `.gz` in the cache.

use crate::bundle_summary::{field_level, level_of, without_codes, written_time, Level, NO_YEAR};
use crate::copies::with_low_disk_priority;
use chrono::{DateTime, Utc};
use regex::bytes::{Regex, RegexBuilder};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, HashMap};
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
/// The times that are kept apart until the chart is drawn.
const SLOTS: usize = 4000;
/// Matches are held in parts of this many, so that none is copied as more are found.
const HELD: usize = 16 * 1024;
/// The buffers that are kept for the next log.
const SPARE: usize = 8;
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
const DELETED: &str = "The file is no longer there: this is what was read of it.";
const AS_OPENED: &str = "A UTF-16 file is shown as it was when it was opened.";
const BOM: &[u8] = b"\xef\xbb\xbf";

/// Why a call is not answered.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Refusal {
    /// No such file, or no such log or filter.
    Missing(String),
    /// The file or the request cannot be taken.
    Refused(String),
    /// The line numbers belong to a generation of the file that is over.
    Replaced,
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
    /// The generation the numbers belong to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generation: Option<u64>,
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

/// Buffers of `CHUNK` bytes, used again and again: asked for anew each time, the memory of a
/// computer that opened many logs would grow far past what they hold.
struct Buffer(Vec<u8>);

static BUFFERS: Mutex<Vec<Vec<u8>>> = Mutex::new(Vec::new());

impl Buffer {
    fn take() -> Buffer {
        let spare = BUFFERS.lock().unwrap_or_else(|e| e.into_inner()).pop();
        Buffer(spare.unwrap_or_else(|| vec![0; CHUNK]))
    }

    /// The bytes of the file at `at`, at most `len` and at most `CHUNK`.
    fn read(&mut self, file: &File, at: u64, len: usize) -> std::io::Result<&[u8]> {
        let len = len.min(self.0.len());
        let filled = fill(file, at, &mut self.0[..len])?;
        Ok(&self.0[..filled])
    }
}

impl Drop for Buffer {
    fn drop(&mut self) {
        let mut spare = BUFFERS.lock().unwrap_or_else(|e| e.into_inner());
        if spare.len() < SPARE {
            spare.push(std::mem::take(&mut self.0));
        }
    }
}

fn fill(file: &File, at: u64, out: &mut [u8]) -> std::io::Result<usize> {
    let len = out.len();
    let mut filled = 0;
    while filled < len {
        match file.read_at(&mut out[filled..], at + filled as u64) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(filled)
}

fn read_at(file: &File, at: u64, len: usize) -> std::io::Result<Vec<u8>> {
    let mut out = vec![0; len];
    let filled = fill(file, at, &mut out)?;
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

/// A line without the byte order mark that may begin a file, and without colour codes.
fn unmarked(line: &[u8]) -> std::borrow::Cow<'_, [u8]> {
    without_codes(line.strip_prefix(BOM).unwrap_or(line))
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
    plain(&String::from_utf8_lossy(&unmarked(line)))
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
        if self.more {
            return entry;
        }
        // A line with a level and no time happened after the entry before it.
        let at = match self.at {
            NONE if self.level != LogLevel::Other => entry.at,
            at => at,
        };
        Entry {
            at,
            level: self.level,
        }
    }
}

#[derive(Deserialize)]
struct JsonHead {
    level: Option<Value>,
    severity: Option<Value>,
    lvl: Option<Value>,
    loglevel: Option<Value>,
    #[serde(rename = "log.level")]
    log_level: Option<Value>,
    date: Option<Value>,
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
    let line = unmarked(&head[..head.len().min(SHOWN)]);
    let line = line.strip_suffix(b"\r").unwrap_or(&line);
    let looked = &line[..line.len().min(LOOKED)];
    let json = (line.first() == Some(&b'{') && length <= SHOWN as u64)
        .then(|| serde_json::from_slice::<JsonHead>(line).ok())
        .flatten();
    // Whether there is an entry that a line could belong to.
    let in_force = entry.at != NONE || entry.level != LogLevel::Other;
    // What goes on from the line before, whatever it says.
    let goes_on = in_force
        && json.is_none()
        && (matches!(line.first(), Some(b' ' | b'\t'))
            || line.starts_with(b"at ")
            || line.starts_with(b"Caused by:"));
    let time = match &json {
        Some(json) => [
            &json.time,
            &json.ts,
            &json.timestamp,
            &json.at_timestamp,
            &json.date,
        ]
        .into_iter()
        .flatten()
        .find_map(|value| json_time(value, now))
        // The names that other loggers give it.
        .or_else(|| written_time(looked, now).map(|(t, kind)| (t.timestamp_millis(), kind))),
        None if goes_on => None,
        None => written_time(looked, now).map(|(t, kind)| (t.timestamp_millis(), kind)),
    };
    let field = json
        .as_ref()
        .and_then(|j| {
            [&j.level, &j.lvl, &j.severity, &j.loglevel, &j.log_level]
                .into_iter()
                .find_map(Option::as_ref)
        })
        .and_then(field_level);
    let (level, level_source) = match field {
        Some(level) => (level_of_proto(level), Some("field")),
        None => {
            let level = level_of_proto(level_of(looked));
            let source = match json {
                Some(_) => "field",
                None => "word",
            };
            (level, (level != LogLevel::Other).then_some(source))
        }
    };
    let said = Said {
        at: time.map_or(NONE, |t| t.0),
        level,
        more: goes_on || (in_force && json.is_none() && time.is_none() && level == LogLevel::Other),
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

/// Lines over time. The slots are kept apart however far they lie from each other, so that one
/// odd time does not widen them all; the chart of at most 600 slices is made when asked for.
#[derive(Clone)]
struct Histogram {
    seconds: i64,
    /// By the number of the slot, counted from 1970.
    slots: BTreeMap<i64, [u64; 3]>,
    /// The slot of the last lines, not yet among the others: most lines go where the one before
    /// went.
    last: Option<(i64, [u64; 3])>,
}

impl Default for Histogram {
    fn default() -> Self {
        Histogram {
            seconds: 1,
            slots: BTreeMap::new(),
            last: None,
        }
    }
}

fn add_counts(sum: &mut [u64; 3], more: [u64; 3]) {
    for (sum, more) in sum.iter_mut().zip(more) {
        *sum += more;
    }
}

/// The slot at which more than `allowed` lines have been passed.
fn first_past<'a>(
    mut slots: impl Iterator<Item = (&'a i64, &'a [u64; 3])>,
    allowed: u64,
) -> Option<i64> {
    let mut seen = 0;
    slots
        .find(|(_, counts)| {
            seen += counts[0];
            seen > allowed
        })
        .map(|(slot, _)| *slot)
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

    fn settle(&mut self) {
        let Some((slot, counts)) = self.last.take() else {
            return;
        };
        add_counts(self.slots.entry(slot).or_default(), counts);
        if self.slots.len() <= SLOTS {
            return;
        }
        while self.slots.len() > SLOTS / 4 * 3 {
            let seconds = Self::coarser(self.seconds);
            let mut slots: BTreeMap<i64, [u64; 3]> = BTreeMap::new();
            for (slot, counts) in std::mem::take(&mut self.slots) {
                let slot = (slot * self.seconds).div_euclid(seconds);
                add_counts(slots.entry(slot).or_default(), counts);
            }
            (self.seconds, self.slots) = (seconds, slots);
        }
    }

    /// `level` is the one the line names itself.
    fn add(&mut self, at: i64, level: LogLevel) {
        if at == NONE {
            return;
        }
        let counts = [
            1,
            u64::from(level == LogLevel::Error),
            u64::from(level == LogLevel::Warning),
        ];
        let second = at.div_euclid(1000);
        let slot = second.div_euclid(self.seconds);
        match &mut self.last {
            Some((last, sum)) if *last == slot => add_counts(sum, counts),
            _ => {
                self.settle();
                self.last = Some((second.div_euclid(self.seconds), counts));
            }
        }
    }

    /// The chart of the span of nearly all lines, and how many are outside it.
    fn buckets(mut self) -> (Option<LogBuckets>, u64) {
        self.settle();
        let total: u64 = self.slots.values().map(|c| c[0]).sum();
        // Where all but the first and last hundredth are.
        let allowed = match total {
            0..10 => 0,
            _ => (total / 100).max(1),
        };
        let (Some(low), Some(high)) = (
            first_past(self.slots.iter(), allowed),
            first_past(self.slots.iter().rev(), allowed),
        ) else {
            return (None, 0);
        };
        let (low, high) = (low.min(high), low.max(high));
        // What is no further from them than they are long, or than a day, belongs to them.
        let reach = (high - low).max(86400 / self.seconds);
        let near = low - reach..=high + reach;
        let mut inside = self.slots.range(near);
        let Some((&first, _)) = inside.next() else {
            return (None, total);
        };
        let last = inside.next_back().map_or(first, |(slot, _)| *slot);
        let mut width = self.seconds;
        let slice = |slot: i64, width: i64| (slot * self.seconds).div_euclid(width);
        while slice(last, width) - slice(first, width) >= SLICES {
            width = Self::coarser(width);
        }
        let start = slice(first, width);
        let mut counts = vec![[0; 3]; (slice(last, width) - start) as usize + 1];
        let mut shown = 0;
        for (&slot, &more) in self.slots.range(first..=last) {
            add_counts(&mut counts[(slice(slot, width) - start) as usize], more);
            shown += more[0];
        }
        let buckets = LogBuckets {
            start: time(start * width * 1000).unwrap_or_default(),
            seconds: width as u64,
            counts,
        };
        (Some(buckets), total - shown)
    }
}

/// Looks for the line to jump to among times in the order of the file.
struct Jump {
    target: i64,
    /// A line at or after the time, not yet borne out by the next.
    candidate: Option<u64>,
}

impl Jump {
    fn new(target: i64) -> Jump {
        Jump {
            target,
            candidate: None,
        }
    }

    /// The line, once it is certain.
    fn see(&mut self, line: u64, at: i64) -> Option<u64> {
        if at == NONE {
            return None;
        }
        if at < self.target {
            self.candidate = None;
            return None;
        }
        let found = self.candidate;
        self.candidate = found.or(Some(line));
        found
    }
}

struct Block {
    offset: u64,
    /// The entry in force before its first line.
    entry: Entry,
    /// The latest time up to its end that the next time does not fall behind.
    reached: i64,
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
    /// The last time, and the block of its line: it counts for jumping when the next one bears
    /// it out, so that one odd time is not jumped to.
    unborne: Option<(usize, i64)>,
    reached: Option<i64>,
    guessed_year: bool,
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
                reached: self.reached.unwrap_or(NONE),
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
            if let Some((block, before)) = self.unborne {
                let borne = before.min(said.at);
                let reached = self.reached.map_or(borne, |t| t.max(borne));
                self.reached = Some(reached);
                for block in &mut self.blocks[block..] {
                    block.reached = reached;
                }
            }
            self.unborne = Some((self.blocks.len() - 1, said.at));
        }
        self.histogram.add(
            self.entry.at,
            match said.more {
                true => LogLevel::Other,
                false => said.level,
            },
        );
        self.note_format(&said);
    }

    fn note_format(&mut self, said: &Said) {
        self.guessed_year |= matches!(said.time, Some("syslog" | "klog"));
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

#[derive(Default)]
struct Hits(Vec<Vec<Hit>>);

impl Hits {
    fn len(&self) -> u64 {
        let full = self.0.len().saturating_sub(1) * HELD;
        (full + self.0.last().map_or(0, Vec::len)) as u64
    }

    fn push(&mut self, hit: Hit) {
        match self.0.last_mut() {
            Some(part) if part.len() < HELD => part.push(hit),
            _ => {
                let mut part = Vec::with_capacity(HELD);
                part.push(hit);
                self.0.push(part);
            }
        }
    }

    fn get(&self, index: usize) -> Option<&Hit> {
        self.0.get(index / HELD)?.get(index % HELD)
    }
}

/// What a filter has found.
struct View {
    id: String,
    hits: Hits,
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
            hits: Hits::default(),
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
        if self.hits.len() < MATCHES {
            self.hits.push(hit);
        }
    }

    /// The matches that can be looked at.
    fn kept(&self) -> u64 {
        let tail = self.tail.is_some() && self.hits.len() < MATCHES;
        self.hits.len() + u64::from(tail)
    }

    /// The match of that number, from 1.
    fn hit(&self, n: u64) -> Option<Hit> {
        match self.hits.get(n.checked_sub(1)? as usize) {
            Some(hit) => Some(*hit),
            None => (n <= self.kept()).then(|| self.tail.map(|t| t.0))?,
        }
    }

    fn answer(&self, generation: u64) -> LogFilter {
        let tail = self.tail.map_or((0, 0), |t| (1, t.1));
        let found = self.found + tail.0;
        let mut histogram = self.histogram.clone();
        if let Some((hit, _)) = self.tail {
            histogram.add(hit.at, level_from(hit.level));
        }
        let buckets = histogram.buckets().0;
        LogFilter {
            filter_id: self.id.clone(),
            generation,
            state: match (self.done, found > MATCHES) {
                (false, _) => LogFilterState::Searching,
                (true, true) => LogFilterState::TooMany,
                (true, false) => LogFilterState::Ready,
            },
            matches: found,
            matched_bytes: self.bytes + tail.1,
            searched_bytes: self.searched,
            buckets,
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
        let line = unmarked(head);
        let line = line.strip_suffix(b"\r").unwrap_or(&line);
        self.words.iter().all(|w| w.is_match(line))
            && self.pattern.as_ref().is_none_or(|p| p.is_match(line))
    }
}

/// Enough of a file to see that it is still the same content.
#[derive(Default)]
struct Mark {
    identity: (u64, u64),
    /// Its start, and the last bytes that were read.
    head: Vec<u8>,
    last: Vec<u8>,
}

/// Whether `file`, now at the path, is what was read: the same file, not shorter, and saying the
/// same at its start and where it was read. With it, the start and length it has now.
fn still_same(file: &File, state: &State) -> (bool, Vec<u8>, u64) {
    let Ok(meta) = file.metadata() else {
        return (true, state.mark.head.clone(), state.bytes);
    };
    let head = read_at(file, 0, HEAD).unwrap_or_default();
    let mark = &state.mark;
    // A file that was emptied and filled again, as logrotate's copytruncate does, is the same
    // file: it is shorter than it was, or says something else where it was read.
    let end = state.read.saturating_sub(mark.last.len() as u64);
    let same = identity(file) == mark.identity
        && meta.len() >= state.bytes
        && head.starts_with(&mark.head)
        && read_at(file, end, mark.last.len()).is_ok_and(|now| now == mark.last);
    (same, head, meta.len())
}

struct State {
    file: Arc<File>,
    bytes: u64,
    read: u64,
    phase: LogState,
    index: Index,
    /// Grows when the file is read anew.
    generation: u64,
    /// What the file at the path was when it was last read.
    mark: Mark,
    /// Whether it is to be looked at now.
    look: bool,
    growing: bool,
    notes: Vec<String>,
    view: Option<View>,
    /// The filter the thread has not taken yet; `Some(None)` ends the one it has.
    asked: Option<Option<Query>>,
}

impl State {
    /// Nothing more is read of it: a search would never end.
    fn fail(&mut self, why: String) {
        self.phase = LogState::Failed;
        self.notes.push(why);
        self.view = None;
        self.asked = None;
    }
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
        let (buckets, outside) = histogram.buckets();
        let mut notes = state.notes.clone();
        if index.guessed_year {
            notes.push(NO_YEAR.into());
        }
        if outside > 0 {
            notes.push(format!(
                "{outside} lines have a time far from the others and are not in the chart."
            ));
        }
        LogFile {
            id: self.id.clone(),
            generation: state.generation,
            path: self.path.clone(),
            host: None,
            bytes: state.bytes,
            read_bytes: state.read,
            state: state.phase,
            lines: index.total(),
            from: from.and_then(time),
            to: to.and_then(time),
            format: index.format.clone(),
            buckets,
            growing: state.growing,
            notes,
        }
    }
}

/// What the thread of a log holds.
struct Worker {
    log: Arc<Log>,
    /// The file that is read: the log, or its unpacked copy.
    source: PathBuf,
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

/// The byte order of a file that begins with a UTF-16 mark: whether the high byte comes first.
fn utf16(head: &[u8]) -> Option<bool> {
    match head.get(..2)? {
        [0xfe, 0xff] => Some(true),
        [0xff, 0xfe] => Some(false),
        _ => None,
    }
}

/// Turns UTF-16 into UTF-8, part by part.
struct Utf8Of {
    big: bool,
    /// The byte and the half of a pair that wait for the next part.
    byte: Option<u8>,
    half: Option<u16>,
    out: String,
}

impl Utf8Of {
    fn new(big: bool) -> Utf8Of {
        Utf8Of {
            big,
            byte: None,
            half: None,
            out: String::new(),
        }
    }

    fn turn(&mut self, part: &[u8]) -> &[u8] {
        let mut bytes = self.byte.take().into_iter().chain(part.iter().copied());
        let mut units: Vec<u16> = self.half.take().into_iter().collect();
        while let Some(first) = bytes.next() {
            let Some(second) = bytes.next() else {
                self.byte = Some(first);
                break;
            };
            units.push(match self.big {
                true => u16::from_be_bytes([first, second]),
                false => u16::from_le_bytes([first, second]),
            });
        }
        if units.last().is_some_and(|u| (0xd800..0xdc00).contains(u)) {
            self.half = units.pop();
        }
        self.out.clear();
        self.out.extend(
            char::decode_utf16(units)
                .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
                .filter(|&c| c != '\u{feff}'),
        );
        self.out.as_bytes()
    }
}

/// Fills `out` as far as `from` goes: the bytes, and why it went no further.
fn read_full(from: &mut dyn Read, out: &mut [u8]) -> (usize, Option<std::io::Error>) {
    let mut filled = 0;
    while filled < out.len() {
        match from.read(&mut out[filled..]) {
            Ok(0) => break,
            Ok(n) => filled += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return (filled, Some(e)),
        }
    }
    (filled, None)
}

/// Makes the copy of a `.gz` or a UTF-16 file in the cache; `seen` hears how much of it was read.
/// Of a damaged `.gz` what could be unpacked is kept, and why it ends there is answered.
fn unpack(log: &Log, to: &Path, seen: impl Fn(u64)) -> Result<Option<String>, String> {
    struct Counted<R>(R, std::rc::Rc<std::cell::Cell<u64>>);
    impl<R: Read> Read for Counted<R> {
        fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
            let n = self.0.read(out)?;
            self.1.set(self.1.get() + n as u64);
            Ok(n)
        }
    }
    let said = |e: std::io::Error| format!("it cannot be unpacked: {e}");
    let file = File::open(&log.path).map_err(said)?;
    let packed = read_at(&file, 0, 2).map_err(said)? == [0x1f, 0x8b];
    let read = std::rc::Rc::new(std::cell::Cell::new(0));
    let counted = Counted(file, read.clone());
    let mut from: Box<dyn Read> = match packed {
        true => Box::new(flate2::read::MultiGzDecoder::new(counted)),
        false => Box::new(counted),
    };
    let mut out = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(to)
        .map_err(said)?;
    let mut part = Buffer::take();
    let mut turned: Option<Utf8Of> = None;
    let mut written = 0u64;
    let mut first = true;
    loop {
        // Looked at after the file is made: a close that came before it found nothing.
        if log.stopped() {
            let _ = std::fs::remove_file(to);
            return Err("closed".into());
        }
        let (n, failed) = read_full(&mut *from, &mut part.0);
        if first {
            turned = utf16(&part.0[..n]).map(Utf8Of::new);
            first = false;
        }
        let data = match &mut turned {
            Some(turned) => turned.turn(&part.0[..n]),
            None => &part.0[..n],
        };
        written += data.len() as u64;
        if written > UNPACKED {
            let _ = std::fs::remove_file(to);
            return Err("It is larger than 2 GB unpacked: unpack it first.".into());
        }
        out.write_all(data).map_err(said)?;
        seen(read.get());
        match failed {
            Some(e) if written == 0 => return Err(said(e)),
            Some(e) => {
                return Ok(Some(format!(
                    "The .gz is damaged or cut: only what could be unpacked is shown ({e})."
                )))
            }
            None if n == 0 => return Ok(None),
            None => {}
        }
    }
}

impl Worker {
    fn run(mut self) {
        let mut buffer = Buffer::take();
        if let Some(cache) = self.log.cache.clone() {
            let log = self.log.clone();
            let unpacked = unpack(&log, &cache, |read| log.state().read = read).and_then(|note| {
                let file = File::open(&cache).map_err(|e| e.to_string())?;
                match is_text(&file) {
                    Ok(true) => Ok((file, note)),
                    _ => Err("It is not a text file.".into()),
                }
            });
            let mut state = self.log.state();
            match unpacked {
                Ok((file, note)) => {
                    state.notes.extend(note);
                    state.bytes = file.metadata().map_or(0, |m| m.len());
                    state.read = 0;
                    state.file = Arc::new(file);
                    self.source = cache;
                }
                Err(why) => {
                    state.fail(why);
                    return;
                }
            }
        }
        while !self.log.stopped() {
            self.take_filter();
            let indexed = self.index_step(&mut buffer);
            let searched = self.search_step(&mut buffer);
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
                    let why = format!("it cannot be read: {e}");
                    self.log.state().fail(why);
                    return;
                }
            }
            let asked = std::mem::take(&mut self.log.state().look);
            if asked || self.looked.elapsed() >= GROWTH {
                self.look();
            }
        }
    }

    fn take_filter(&mut self) {
        if let Some(query) = self.log.state().asked.take() {
            self.search = query.map(Search::new);
        }
    }

    fn index_step(&mut self, buffer: &mut Buffer) -> std::io::Result<bool> {
        let (file, bytes) = {
            let state = self.log.state();
            (state.file.clone(), state.bytes)
        };
        let position = self.lines.position();
        let part = match position < bytes {
            true => buffer.read(&file, position, (bytes - position) as usize)?,
            false => &[],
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
            let last = &mut state.mark.last;
            last.extend_from_slice(&part[part.len().saturating_sub(HEAD)..]);
            last.drain(..last.len().saturating_sub(HEAD));
            state.index.tail = None;
            let (index, now) = (&mut state.index, self.now);
            self.lines.feed(part, |start, len, head| {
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
                state.index.note_format(&said);
            }
            state.phase = LogState::Ready;
        }
        Ok(!part.is_empty())
    }

    fn search_step(&mut self, buffer: &mut Buffer) -> std::io::Result<bool> {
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
            let part = buffer.read(&file, position, (read - position) as usize)?;
            let mut hits = Vec::new();
            let now = self.now;
            let (query, count, entry) = (&search.query, &mut search.count, &mut search.entry);
            search.lines.feed(part, |offset, len, head| {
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
        let file = match File::open(&self.source) {
            Ok(file) => file,
            Err(e) => {
                if e.kind() == std::io::ErrorKind::NotFound {
                    let mut state = self.log.state();
                    if !state.notes.iter().any(|n| n == DELETED) {
                        state.notes.push(DELETED.into());
                        state.growing = false;
                    }
                }
                return;
            }
        };
        let mut state = self.log.state();
        state.notes.retain(|n| n != DELETED);
        let (same, head, bytes) = still_same(&file, &state);
        state.mark.head = head;
        if same {
            if bytes > state.bytes {
                state.bytes = bytes;
                state.growing = true;
            }
            return;
        }
        state.mark.identity = identity(&file);
        state.mark.last.clear();
        self.lines = Splitter::new(0, SHOWN);
        state.file = Arc::new(file);
        state.bytes = bytes;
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
    let head = head.strip_prefix(BOM).unwrap_or(head);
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

/// Whether a filter has no words, pattern, levels and times: it ends the one before it.
pub fn asks_nothing(ask: &LogsFilter) -> bool {
    let empty = |text: &Option<String>| text.as_deref().is_none_or(str::is_empty);
    empty(&ask.pattern)
        && ask.words.as_deref().is_none_or(|w| w.trim().is_empty())
        && ask.levels.is_empty()
        && ask.from.is_none()
        && ask.to.is_none()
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

    /// Has a file that changed where it lies read anew before anything is answered from it.
    fn current(log: &Log) {
        if log.cache.is_some() {
            return;
        }
        // One that is gone is still what was read of it.
        let Ok(file) = File::open(&log.path) else {
            return;
        };
        let generation = {
            let mut state = log.state();
            if state.phase == LogState::Failed || still_same(&file, &state).0 {
                return;
            }
            state.look = true;
            state.generation
        };
        log.wake.notify_all();
        let until = Instant::now() + Duration::from_secs(3);
        while log.state().generation == generation && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Opens a log under an id the caller chose, and starts to read it.
    pub fn open(&self, id: &str, path: &str, cache: &Path) -> Result<LogFile, Refusal> {
        self.open_at(id, path, cache, 1)
    }

    /// Opens it as that generation: a log that was open before goes on from where it was.
    pub fn open_at(
        &self,
        id: &str,
        path: &str,
        cache: &Path,
        generation: u64,
    ) -> Result<LogFile, Refusal> {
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
        let wide = utf16(&head).is_some();
        // Read from a copy in the cache.
        let packed = wide || head.starts_with(&[0x1f, 0x8b]);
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
                generation: generation.max(1),
                mark: Mark {
                    identity: identity(&file),
                    head,
                    last: Vec::new(),
                },
                look: false,
                growing: false,
                notes: match wide {
                    true => vec![AS_OPENED.into()],
                    false => Vec::new(),
                },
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
            .map(|v| v.answer(state.generation));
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
        Self::current(&log);
        let state = log.state();
        let generation = state.generation;
        if ask.generation.is_some_and(|asked| asked != generation) {
            return Err(Refusal::Replaced);
        }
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
                    if hit.more {
                        said.at = NONE;
                    }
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
        // Changed while they were read: they may not be the lines that were asked for.
        if ask.generation.is_some() {
            Self::current(&log);
            if log.state().generation != generation {
                return Err(Refusal::Replaced);
            }
        }
        Ok(LogLines {
            generation,
            lines,
            first: from,
            total: Some(total),
        })
    }

    pub fn filter(&self, filter_id: &str, ask: &LogsFilter) -> Result<LogFilter, Refusal> {
        let log = self.looked_at(&ask.id)?;
        if asks_nothing(ask) {
            let mut state = log.state();
            state.view = None;
            state.asked = Some(None);
            drop(state);
            log.wake.notify_all();
            let generation = log.state().generation;
            let mut answer = View::new(filter_id).answer(generation);
            answer.state = LogFilterState::Ready;
            return Ok(answer);
        }
        let query = Query::compile(filter_id, ask)?;
        let mut state = log.state();
        if state.phase == LogState::Failed {
            return Err(refused(state.notes.last().cloned().unwrap_or_default()));
        }
        let view = View::new(filter_id);
        let answer = view.answer(state.generation);
        state.view = Some(view);
        state.asked = Some(Some(query));
        drop(state);
        log.wake.notify_all();
        Ok(answer)
    }

    pub fn at(&self, ask: &LogsAt) -> Result<LogPlace, Refusal> {
        let log = self.looked_at(&ask.id)?;
        let target = ask.time.timestamp_millis();
        let state = log.state();
        // The first line in the order of the file at or after that time, whose next time is too.
        if let Some(filter_id) = &ask.filter_id {
            let view = state.view.as_ref().filter(|v| &v.id == filter_id);
            let view = view.ok_or_else(no_filter)?;
            let mut jump = Jump::new(target);
            let line = (1..=view.kept())
                .filter_map(|n| Some((n, view.hit(n)?)))
                .filter(|(_, hit)| !hit.more)
                .find_map(|(n, hit)| jump.see(n, hit.at));
            let line = line.or(jump.candidate).unwrap_or(view.kept());
            return Ok(LogPlace { line });
        }
        let index = &state.index;
        let total = index.total();
        let at = index
            .blocks
            .partition_point(|b| b.reached == NONE || b.reached < target);
        // Past what the lines bear out, only the last time of all can be it.
        let at = match (index.blocks.get(at), index.unborne) {
            (Some(_), _) => at,
            (None, Some((block, last))) if last >= target => block,
            _ => index.blocks.len().saturating_sub(1),
        };
        let Some(block) = index.blocks.get(at) else {
            return Ok(LogPlace { line: total });
        };
        let (offset, mut entry, mut n) = (block.offset, block.entry, at as u64 * EVERY);
        let reader = Lines::of(&state);
        drop(state);
        let now = Utc::now();
        let mut jump = Jump::new(target);
        let mut line = None;
        reader
            .walk(offset, |_, len, head, ended| {
                n += 1;
                let said = classify(head, len - u64::from(ended), &mut entry, now);
                line = jump.see(n, said.at);
                line.is_none()
            })
            .map_err(|e| refused(format!("it cannot be read: {e}")))?;
        let line = line.or(jump.candidate).unwrap_or(total);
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
        Self::current(&log);
        let before = log.state().generation;
        let asked = cursor.map(|c| c.generation).or(selection.generation);
        if asked.is_some_and(|asked| asked != before) {
            return Err(Refusal::Replaced);
        }
        let part = self.part_of(&log, selection, cursor, max);
        // Changed while it was read: nothing of it is given.
        Self::current(&log);
        let unchanged = log.state().generation == before;
        match unchanged {
            true => part,
            false => Err(Refusal::Replaced),
        }
    }

    fn part_of(
        &self,
        log: &Log,
        selection: &Selection,
        cursor: Option<Cursor>,
        max: usize,
    ) -> Result<Part, Refusal> {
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
            Some(cursor) if cursor.generation != generation => return Err(Refusal::Replaced),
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
                    && view.is_some_and(|v| v.answer(generation).matches > MATCHES);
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
            // Said after a line of which only the beginning is given.
            let mut mark = None;
            let before = cursor.written - cursor.inside;
            if before + length > GIVEN {
                cursor.cut = true;
                // Whole lines. A huge line among others is cut, so that those after it follow;
                // of the only one left, its beginning.
                if before == 0 && cursor.item == cursor.last {
                    wanted = GIVEN;
                } else if length > SHOWN as u64 && before + SHOWN as u64 + 100 <= GIVEN {
                    wanted = SHOWN as u64;
                    let end =
                        read_at(&reader.file, cursor.offset + length - 1, 1).map_err(failed)?;
                    let whole = length - u64::from(end == b"\n");
                    mark = Some(format!(" [line cut here: it has {whole} bytes]\n"));
                } else {
                    done = true;
                    continue;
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
                done = cursor.item == cursor.last || (wanted < length && mark.is_none());
                if let Some(mark) = mark {
                    data.extend_from_slice(mark.as_bytes());
                    cursor.written += mark.len() as u64;
                }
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
