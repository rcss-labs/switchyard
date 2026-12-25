//! The reader for big logs: what it holds, what it asks for and what it says. It never holds more
//! than one answer of lines, those around the screen. Times are the clock as the log wrote it and
//! are formatted in UTC, never in the local zone. No GTK.

use crate::copies::visible;
use crate::plan::{each, plain, replace_unknown};
use chrono::{DateTime, Datelike, NaiveDate, NaiveDateTime, NaiveTime, Utc};
use serde_json::Value;
use switchyard_proto::logs::{
    LogBuckets, LogFile, LogFilter, LogFilterState, LogLevel, LogLine, LogLines, LogState,
};

/// The most lines one answer has.
const MOST_LINES: u64 = 500;
/// The most of a line that a row draws.
const ROW_CHARS: usize = 2000;
/// The most that is given to an agent.
pub const GIVE_BYTES: u64 = 25_000_000;
/// The most that is copied.
pub const COPY_BYTES: usize = 1_000_000;

pub fn supported(capabilities: &[String]) -> bool {
    let wanted = switchyard_proto::CAPABILITY_LOGS;
    capabilities.iter().any(|c| c == wanted)
}

fn unreadable(e: serde_json::Error) -> String {
    format!("The log could not be read: {e}")
}

pub fn read_file(mut value: Value) -> Result<LogFile, String> {
    replace_unknown::<LogState>(&mut value, "state", "ready");
    serde_json::from_value(value).map_err(unreadable)
}

pub fn read_filter(mut value: Value) -> Result<LogFilter, String> {
    replace_unknown::<LogFilterState>(&mut value, "state", "ready");
    serde_json::from_value(value).map_err(unreadable)
}

pub fn read_lines(mut value: Value) -> Result<LogLines, String> {
    for line in each(&mut value, "lines") {
        replace_unknown::<LogLevel>(line, "level", "other");
    }
    serde_json::from_value(value).map_err(unreadable)
}

/// A search over a file that was read anew: what it counted is of the old one.
pub(crate) fn outdate(filter: &mut LogFilter, generation: u64) {
    *filter = LogFilter {
        filter_id: std::mem::take(&mut filter.filter_id),
        state: LogFilterState::Searching,
        generation,
        matches: 0,
        matched_bytes: 0,
        searched_bytes: 0,
        buckets: None,
    };
}

pub fn clock(at: DateTime<Utc>) -> String {
    at.format("%Y-%m-%d %H:%M:%S").to_string()
}

/// The clock of a row: the year is said above the lines.
pub fn short_clock(at: DateTime<Utc>) -> String {
    at.format("%m-%d %H:%M:%S").to_string()
}

pub fn level_word(level: LogLevel) -> &'static str {
    match level {
        LogLevel::Error => "error",
        LogLevel::Warning => "warning",
        LogLevel::Info => "info",
        LogLevel::Debug => "debug",
        LogLevel::Other => "other",
    }
}

/// "48 KB", "9.4 GB".
pub fn size(bytes: u64) -> String {
    let (of, unit) = match bytes {
        0..=999 => return format!("{bytes} B"),
        1_000..=999_999 => (1e3, "KB"),
        1_000_000..=999_999_999 => (1e6, "MB"),
        _ => (1e9, "GB"),
    };
    let n = bytes as f64 / of;
    match n < 10.0 {
        true => format!("{n:.1} {unit}"),
        false => format!("{n:.0} {unit}"),
    }
}

/// While the file is read.
pub fn progress(file: &LogFile) -> Option<String> {
    (file.state == LogState::Reading).then(|| {
        let all = size(file.bytes);
        let read = size(file.read_bytes);
        let read = match read.split_once(' ') {
            Some((n, unit)) if all.ends_with(unit) => n.to_string(),
            _ => read,
        };
        format!("read {read} of {all}")
    })
}

pub fn give_words(bytes: Option<u64>) -> String {
    match bytes.filter(|b| *b > GIVE_BYTES) {
        Some(bytes) => format!("Give the first 25 MB of {}", size(bytes)),
        None => "Give to an agent".into(),
    }
}

/// One row: the text as it is, cut for the screen.
pub fn row_text(line: &LogLine) -> String {
    let flat: String = line
        .text
        .chars()
        .take(ROW_CHARS)
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let flat = visible(&flat);
    match line.cut {
        Some(all) => format!(
            "{flat} \u{2026} (cut, {} in all)",
            size(all).replace(".3 MB", ".2 MB")
        ),
        None if line.text.chars().nth(ROW_CHARS).is_some() => format!("{flat} \u{2026}"),
        None => flat,
    }
}

/// The line as it is shown on its own, with all fields of a JSON line.
pub fn whole_text(line: &LogLine) -> String {
    let spelled: Vec<String> = line.text.split('\n').map(visible).collect();
    let mut text = spelled.join("\n");
    if let Some(fields) = &line.fields {
        let mut keys: Vec<&String> = fields.keys().collect();
        keys.sort_unstable();
        let lines: Vec<String> = keys
            .iter()
            .map(|key| {
                let value = &fields[*key];
                let value = value
                    .as_str()
                    .map_or_else(|| value.to_string(), str::to_string);
                format!("{}: {}", plain(key, 80), plain(&value, 4000))
            })
            .collect();
        text = format!("{text}\n\n{}", lines.join("\n"));
    }
    text
}

/// A time the owner typed, on the clock of the log. What it leaves out is taken from `base`.
pub fn parse_time(text: &str, base: Option<DateTime<Utc>>) -> Option<DateTime<Utc>> {
    let text = text.trim();
    let base = base.unwrap_or_default().date_naive();
    let time = |t: &str| {
        NaiveTime::parse_from_str(t, "%H:%M:%S")
            .or_else(|_| NaiveTime::parse_from_str(t, "%H:%M"))
            .ok()
    };
    let date = |day: &str| {
        NaiveDate::parse_from_str(day, "%Y-%m-%d")
            .or_else(|_| NaiveDate::parse_from_str(&format!("{}-{day}", base.year()), "%Y-%m-%d"))
            .ok()
    };
    let at: NaiveDateTime = match text.split_once([' ', 'T']) {
        Some((day, rest)) => date(day)?.and_time(time(rest)?),
        None => match time(text) {
            Some(time) => base.and_time(time),
            None => date(text)?.and_time(NaiveTime::default()),
        },
    };
    Some(at.and_utc())
}

/// The times between two places of the histogram, as parts of its width.
pub fn bucket_span(buckets: &LogBuckets, a: f64, b: f64) -> (DateTime<Utc>, DateTime<Utc>) {
    let n = buckets.counts.len().max(1);
    let at = |part: f64| ((part.clamp(0.0, 1.0) * n as f64) as usize).min(n - 1);
    let (first, last) = (at(a.min(b)), at(a.max(b)));
    let slice =
        |i: usize| buckets.start + chrono::Duration::seconds((buckets.seconds * i as u64) as i64);
    (slice(first), slice(last + 1))
}

/// The place in one open log: what is on screen, what is held and what is selected. Lines, or with
/// a filter matches, are numbered from 1.
/// Where the owner was in a log: kept while it is opened again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Place {
    top: u64,
    anchor: u64,
    cursor: Option<u64>,
    follow: bool,
}

pub struct Reader {
    file: LogFile,
    filter: Option<LogFilter>,
    top: u64,
    rows: u64,
    held: Vec<LogLine>,
    first: u64,
    /// The question that is on its way.
    asked: Option<u64>,
    /// Goes up when what the places stand for changes; an older answer is dropped.
    generation: u64,
    follow: bool,
    cursor: Option<u64>,
    anchor: u64,
    /// The last question: from where.
    last_from: u64,
    /// An answer brought nothing new: these lines do not fit one answer.
    stuck: bool,
    /// A place to go back to once the file, or its search, has got that far.
    back: Option<(Place, bool)>,
}

impl Reader {
    pub fn new(file: LogFile) -> Reader {
        Reader {
            file,
            filter: None,
            top: 1,
            rows: 1,
            held: vec![],
            first: 1,
            asked: None,
            generation: 0,
            follow: false,
            cursor: None,
            anchor: 1,
            last_from: 1,
            stuck: false,
            back: None,
        }
    }

    /// Goes up when what the places stand for changes.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// The file's generation, as the lines on screen have it; `None`: Core does not say.
    pub fn file_generation(&self) -> Option<u64> {
        (self.file.generation != 0).then_some(self.file.generation)
    }

    pub fn file(&self) -> &LogFile {
        &self.file
    }

    pub fn filter(&self) -> Option<&LogFilter> {
        self.filter.as_ref()
    }

    /// The lines, or the matches.
    pub fn total(&self) -> u64 {
        self.filter.as_ref().map_or(self.file.lines, |f| f.matches)
    }

    pub fn top(&self) -> u64 {
        self.top
    }

    pub fn rows(&self) -> u64 {
        self.rows
    }

    /// How many lines are held.
    pub fn held(&self) -> usize {
        self.held.len()
    }

    fn last_top(&self) -> u64 {
        self.total().saturating_sub(self.rows) + 1
    }

    pub fn place(&self) -> Place {
        // A place that is still waited for is the one to keep.
        if let Some((place, _)) = self.back {
            return place;
        }
        Place {
            top: self.top,
            anchor: self.anchor,
            cursor: self.cursor,
            follow: self.follow,
        }
    }

    /// Goes back to a place of this file as it was open before; `searched`: under its search.
    pub fn restore(&mut self, place: Place, searched: bool) {
        self.back = Some((place, searched));
        self.settle();
    }

    /// Takes the kept place once everything that leads to it is there.
    fn settle(&mut self) {
        let Some((place, searched)) = self.back else {
            return;
        };
        let found = self
            .filter
            .as_ref()
            .is_some_and(|f| f.state != LogFilterState::Searching);
        if self.file.state == LogState::Reading || searched != self.filter.is_some() {
            return;
        }
        if searched && !found {
            return;
        }
        self.back = None;
        self.follow = place.follow;
        self.top = match place.follow {
            true => self.last_top(),
            false => place.top.clamp(1, self.last_top()),
        };
        self.cursor = place.cursor.filter(|c| *c <= self.total());
        self.anchor = place.anchor.clamp(1, self.total().max(1));
    }

    pub fn set_rows(&mut self, rows: u32) {
        self.rows = u64::from(rows.clamp(1, 160));
        if self.follow {
            self.top = self.last_top();
        }
    }

    pub fn scroll_to(&mut self, top: u64) {
        // What the owner does counts, not where he was.
        self.back = None;
        let top = top.clamp(1, self.last_top());
        self.stuck &= top == self.top;
        self.top = top;
    }

    pub fn follow(&mut self, follow: bool) {
        self.follow = follow;
        if follow {
            self.top = self.last_top();
        }
    }

    pub fn following(&self) -> bool {
        self.follow
    }

    fn forget(&mut self) {
        self.generation += 1;
        self.held.clear();
        self.first = 1;
        self.asked = None;
        self.stuck = false;
    }

    /// The file was read anew, under this generation: nothing that was read of it stands.
    fn read_anew(&mut self, generation: u64) {
        self.file.generation = generation;
        if let Some(filter) = &mut self.filter {
            outdate(filter, generation);
        }
        self.forget();
        self.cursor = None;
    }

    /// What Core says the file is now. One that shrank or was replaced is another file: what was
    /// held, chosen and looked at means nothing in it. One of an older generation is not taken.
    pub fn update(&mut self, file: LogFile) {
        if file.generation != 0 && file.id == self.file.id {
            if file.generation < self.file.generation {
                return;
            }
            if self.file.generation != 0 && file.generation > self.file.generation {
                self.read_anew(file.generation);
                self.file = file;
                // The place stays, as far as the file still goes; matches come later.
                if self.follow {
                    self.top = self.last_top();
                }
                self.settle();
                return;
            }
        }
        // Where it begins is not what it is: that moves while a file is read. With a generation only that says the file was read anew.
        let shrank = file.lines < self.file.lines || file.bytes < self.file.bytes;
        let replaced = file.generation == 0 && shrank || file.id != self.file.id;
        let at_end = self.top >= self.last_top();
        let grew = file.lines > self.file.lines;
        self.file = file;
        if replaced {
            self.forget();
            self.top = 1;
            self.cursor = None;
        }
        // Only new lines move the view, and only one that was at the end.
        if self.follow && (grew && at_end || replaced) {
            self.top = self.last_top();
        }
        self.settle();
    }

    pub fn set_filter(&mut self, filter: Option<LogFilter>) {
        if let Some(generation) = filter.as_ref().map(|f| f.generation) {
            if generation != 0 && self.file.generation != 0 {
                if generation < self.file.generation {
                    return;
                }
                if generation > self.file.generation {
                    self.read_anew(generation);
                }
            }
        }
        let same = match (&self.filter, &filter) {
            (Some(a), Some(b)) => a.filter_id == b.filter_id && b.matches >= a.matches,
            (None, None) => true,
            _ => false,
        };
        // Taking the search away goes to the line of the chosen match, or of the top one.
        let back = (filter.is_none() && !same).then(|| {
            let chosen = self.cursor.and_then(|c| self.line(c)).map(|l| l.n);
            (chosen, chosen.or_else(|| self.line(self.top).map(|l| l.n)))
        });
        let at_end = self.top >= self.last_top();
        let grew = filter.as_ref().map_or(0, |f| f.matches) > self.total();
        self.filter = filter;
        if !same {
            self.forget();
            self.top = 1;
            self.cursor = None;
            self.follow = false;
            if let Some((chosen, Some(line))) = back {
                self.scroll_to(line);
                if let Some(chosen) = chosen {
                    self.select(chosen, false);
                }
            }
        } else if self.follow && grew && at_end {
            self.top = self.last_top();
        }
        self.settle();
    }

    /// The line at a place, when it is held.
    pub fn line(&self, place: u64) -> Option<&LogLine> {
        let at = place.checked_sub(self.first)?;
        self.held.get(at as usize)
    }

    /// What to ask for, `(from_line, count, generation)`: nothing while the screen is held or a
    /// question is on its way. An answer may be cut short by its size: then from the top of the
    /// screen, and on from what is held.
    pub fn want(&mut self) -> Option<(u64, u32, u64)> {
        if self.asked.is_some() || self.stuck || self.total() == 0 {
            return None;
        }
        self.top = self.top.min(self.last_top());
        let end = (self.top + self.rows).min(self.total() + 1);
        let held_to = self.first + self.held.len() as u64;
        let has_top = !self.held.is_empty() && self.first <= self.top && self.top < held_to;
        if has_top && held_to >= end {
            return None;
        }
        let above = self.top.saturating_sub(self.rows).max(1);
        let short = self.last_from == above && !self.held.is_empty() && held_to <= self.top;
        let from = match (has_top, short) {
            (true, _) => held_to,
            (false, true) => self.top,
            (false, false) => above,
        };
        let count = (self.rows * 3).min(MOST_LINES) as u32;
        self.asked = Some(self.generation);
        self.last_from = from;
        Some((from, count, self.generation))
    }

    /// An answer; false when it is of what is no longer shown.
    pub fn take(&mut self, generation: u64, lines: LogLines) -> bool {
        if generation != self.generation {
            return false;
        }
        self.asked = None;
        let shown = self.file.generation;
        if shown != 0 && lines.generation != 0 && lines.generation != shown {
            if lines.generation > shown {
                self.read_anew(lines.generation);
            }
            return false;
        }
        let held_to = self.first + self.held.len() as u64;
        let goes_on = !self.held.is_empty()
            && lines.first == held_to
            && self.first <= self.top
            && self.top < held_to;
        if goes_on {
            self.stuck = lines.lines.is_empty();
            self.held.extend(lines.lines);
            // What is far above the screen is let go.
            let above = self.top.saturating_sub(self.rows).max(self.first);
            let drop = (above - self.first) as usize;
            self.held.drain(..drop.min(self.held.len()));
            self.first = above;
        } else {
            self.stuck = lines.lines.is_empty();
            self.first = lines.first;
            self.held = lines.lines;
        }
        true
    }

    /// A question that was not answered; it may be asked again.
    pub fn failed(&mut self, generation: u64) {
        if generation == self.generation {
            self.asked = None;
        }
    }

    pub fn select(&mut self, place: u64, extend: bool) {
        if !extend || self.cursor.is_none() {
            self.anchor = place;
        }
        self.cursor = Some(place);
    }

    /// The keyboard: moves the cursor, and the view with it.
    pub fn step(&mut self, by: i64, extend: bool) {
        if self.total() == 0 {
            return;
        }
        let from = self.cursor.unwrap_or(self.top);
        let to = from.saturating_add_signed(by).clamp(1, self.total());
        self.select(to, extend);
        if to < self.top {
            self.scroll_to(to);
        } else if to >= self.top + self.rows {
            self.scroll_to(to + 1 - self.rows);
        }
        self.follow = false;
    }

    pub fn cursor(&self) -> Option<u64> {
        self.cursor
    }

    pub fn selection(&self) -> Option<(u64, u64)> {
        let cursor = self.cursor?;
        Some((cursor.min(self.anchor), cursor.max(self.anchor)))
    }
}
