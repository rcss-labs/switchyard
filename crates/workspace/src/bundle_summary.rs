//! What is in an unpacked bundle: folders, times, lines that say error or warning. Everything read
//! here is text of a stranger: it is counted and named, never followed.

use crate::bundle::{plain, size, thousands, Written};
use crate::copies::with_low_disk_priority;
use crate::safeio::Dir;
use chrono::{DateTime, Datelike, NaiveDate, NaiveDateTime, TimeZone, Utc};
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs::File;
use std::io::Read;
use std::os::unix::fs::FileExt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use switchyard_proto::bundle::{Bundle, BundleCounted, BundleErrors, BundleFile, BundleFolder};

/// Read for times at each end of a file.
const ENDS: u64 = 64 * 1024;
/// The longest part of a line that is looked at.
const LINE: usize = 16 * 1024;
const COUNTING: Duration = Duration::from_secs(60);
const SHOWN: usize = 10;
const FOLDERS: usize = 50;
const READABLE: &str = "The agent can read everything in this bundle.";
pub(crate) const NO_YEAR: &str = "The log writes no year: it was taken from today's date.";

fn open(root: &Dir, file: &Written) -> Option<File> {
    let (name, above) = file.parts.split_last()?;
    let mut dir = root.try_clone().ok()?;
    for part in above {
        dir = dir.subdir(part).ok()?;
    }
    dir.open_regular_for_read(name, u64::MAX).ok().flatten()
}

fn read_at(file: &File, at: u64, len: u64) -> Vec<u8> {
    let mut out = vec![0; len as usize];
    let mut filled = 0;
    while filled < out.len() {
        match file.read_at(&mut out[filled..], at + filled as u64) {
            Ok(0) | Err(_) => break,
            Ok(n) => filled += n,
        }
    }
    out.truncate(filled);
    out
}

fn digits(text: &[u8], at: usize, count: usize) -> Option<u32> {
    let part = text.get(at..at + count)?;
    part.iter()
        .all(u8::is_ascii_digit)
        .then(|| part.iter().fold(0, |n, d| n * 10 + u32::from(d - b'0')))
}

/// The clock at `at`, on a day, and where it ends. Seconds may be left out.
fn clock(text: &[u8], at: usize, day: NaiveDate) -> Option<(NaiveDateTime, usize)> {
    if text.get(at + 2) != Some(&b':') {
        return None;
    }
    let (hour, minute) = (digits(text, at, 2)?, digits(text, at + 3, 2)?);
    let mut end = at + 5;
    let mut second = 0;
    if text.get(end) == Some(&b':') {
        second = digits(text, end + 1, 2)?;
        end += 3;
        // A fraction.
        if matches!(text.get(end), Some(b'.' | b','))
            && text.get(end + 1).is_some_and(u8::is_ascii_digit)
        {
            end += 1;
            end += text[end..]
                .iter()
                .take_while(|c| c.is_ascii_digit())
                .count();
        }
    }
    if text.get(end).is_some_and(u8::is_ascii_digit) {
        return None;
    }
    Some((day.and_hms_opt(hour, minute, second)?, end))
}

/// "Z", "+02:00" or "+0200" at `at`: the offset and where it ends. Without one, none.
fn zone(text: &[u8], at: usize) -> (chrono::Duration, usize) {
    let none = chrono::Duration::zero();
    let sign = match text.get(at) {
        Some(b'+') => 1,
        Some(b'-') => -1,
        Some(b'Z') => return (none, at + 1),
        _ => return (none, at),
    };
    let colon = usize::from(text.get(at + 3) == Some(&b':'));
    let parts = digits(text, at + 1, 2).zip(digits(text, at + 3 + colon, 2));
    match parts {
        Some((hours, minutes)) => (
            chrono::Duration::minutes(sign * i64::from(hours * 60 + minutes)),
            at + 5 + colon,
        ),
        None => (none, at),
    }
}

fn month(name: &[u8]) -> Option<u32> {
    const MONTHS: [&[u8]; 12] = [
        b"Jan", b"Feb", b"Mar", b"Apr", b"May", b"Jun", b"Jul", b"Aug", b"Sep", b"Oct", b"Nov",
        b"Dec",
    ];
    MONTHS.iter().position(|m| *m == name).map(|i| i as u32 + 1)
}

/// A time as a line writes it.
struct Stamp {
    /// The clock as written.
    local: NaiveDateTime,
    /// What is to be taken from it for UTC; zero when the line says nothing.
    offset: chrono::Duration,
    /// `iso`, `syslog`, `common_log`, `epoch`, `apache`, `redis` or `klog`.
    kind: &'static str,
    /// Where the time ends in the line.
    end: usize,
}

fn stamped(local: NaiveDateTime, kind: &'static str, end: usize) -> Stamp {
    Stamp {
        local,
        offset: chrono::Duration::zero(),
        kind,
        end,
    }
}

/// A day without a year: this one, or the last one for a day still to come.
fn this_year(
    text: &[u8],
    at: usize,
    month: u32,
    day: u32,
    now: DateTime<Utc>,
) -> Option<(NaiveDateTime, usize)> {
    let in_year = |year| clock(text, at, NaiveDate::from_ymd_opt(year, month, day)?);
    let found = in_year(now.year());
    match found {
        Some((time, _)) if time <= (now + chrono::Duration::days(1)).naive_utc() => found,
        _ => in_year(now.year() - 1),
    }
}

/// 2026-03-01T10:11:12.345+02:00, with a space in place of the T, and 2026/03/01 10:11:12.
fn iso(line: &[u8], at: usize) -> Option<Stamp> {
    let t = line.get(at..)?;
    if !(t.len() >= 16 && matches!(t[4], b'-' | b'/') && t[7] == t[4]) {
        return None;
    }
    if !matches!(t[10], b'T' | b' ') {
        return None;
    }
    let year = digits(t, 0, 4)? as i32;
    let day = NaiveDate::from_ymd_opt(year, digits(t, 5, 2)?, digits(t, 8, 2)?)?;
    let (local, end) = clock(t, 11, day)?;
    let (offset, end) = zone(t, end);
    Some(Stamp {
        local,
        offset,
        kind: "iso",
        end: at + end,
    })
}

/// 24/Feb/2026:09:14:02 +0100 of web servers, inside its brackets.
fn common_log(line: &[u8], at: usize) -> Option<Stamp> {
    let t = line.get(at..)?;
    if !(t.len() >= 20 && t[2] == b'/' && t[6] == b'/' && t[11] == b':') {
        return None;
    }
    let year = digits(t, 7, 4)? as i32;
    let day = NaiveDate::from_ymd_opt(year, month(&t[3..6])?, digits(t, 0, 2)?)?;
    let (local, end) = clock(t, 12, day)?;
    let (offset, end) = match t.get(end) {
        Some(b' ') => zone(t, end + 1),
        _ => (chrono::Duration::zero(), end),
    };
    Some(Stamp {
        local,
        offset,
        kind: "common_log",
        end: at + end,
    })
}

/// "Dec 24 09:14:02".
fn syslog(line: &[u8], at: usize, now: DateTime<Utc>) -> Option<Stamp> {
    let t = line.get(at..)?;
    if t.len() < 15 || t[3] != b' ' || t[6] != b' ' {
        return None;
    }
    let month = month(&t[..3])?;
    let day = match t[4] {
        b' ' => digits(t, 5, 1)?,
        _ => digits(t, 4, 2)?,
    };
    let (local, end) = this_year(t, 7, month, day, now)?;
    Some(stamped(local, "syslog", at + end))
}

/// "Sun Mar 01 10:11:44.123456 2026" of Apache, and as `ctime` writes it.
fn apache(line: &[u8], at: usize) -> Option<Stamp> {
    let t = line.get(at..)?;
    const DAYS: [&[u8]; 7] = [b"Mon", b"Tue", b"Wed", b"Thu", b"Fri", b"Sat", b"Sun"];
    if t.len() < 20 || !DAYS.contains(&&t[..3]) || t[3] != b' ' || t[7] != b' ' {
        return None;
    }
    let month = month(&t[4..7])?;
    let day = match t[8] {
        b' ' => digits(t, 9, 1)?,
        _ => digits(t, 8, 2)?,
    };
    // The year stands after the clock.
    let after = 11 + t.get(11..)?.iter().position(|&c| c == b' ')?;
    let year = digits(t, after + 1, 4)? as i32;
    let day = NaiveDate::from_ymd_opt(year, month, day)?;
    let (local, _) = clock(t, 11, day)?;
    Some(stamped(local, "apache", at + after + 5))
}

/// "01 Mar 2026 10:11:12.123" of Redis.
fn redis(line: &[u8], at: usize) -> Option<Stamp> {
    let t = line.get(at..)?;
    if t.len() < 20 || t[2] != b' ' || t[6] != b' ' || t[11] != b' ' {
        return None;
    }
    let year = digits(t, 7, 4)? as i32;
    let day = NaiveDate::from_ymd_opt(year, month(&t[3..6])?, digits(t, 0, 2)?)?;
    let (local, end) = clock(t, 12, day)?;
    Some(stamped(local, "redis", at + end))
}

/// The "E0301 10:11:12.123456" of klog: the severity, and the time without a year.
fn klog(line: &[u8], at: usize, now: DateTime<Utc>) -> Option<(Level, Stamp)> {
    let t = line.get(at..)?;
    let level = match t.first()? {
        b'I' => Level::Info,
        b'W' => Level::Warning,
        b'E' | b'F' => Level::Error,
        _ => return None,
    };
    if t.get(5) != Some(&b' ') {
        return None;
    }
    let (local, end) = this_year(t, 6, digits(t, 1, 2)?, digits(t, 3, 2)?, now)?;
    Some((level, stamped(local, "klog", at + end)))
}

/// Seconds or milliseconds since 1970: 10 or 13 digits, and how many bytes they take.
fn epoch_number(text: &[u8]) -> Option<(NaiveDateTime, usize)> {
    let count = text
        .iter()
        .take(14)
        .take_while(|c| c.is_ascii_digit())
        .count();
    let number: i64 = std::str::from_utf8(&text[..count]).ok()?.parse().ok()?;
    let mut end = count;
    let millis = match count {
        10 => {
            let mut fraction = 0;
            if text.get(end) == Some(&b'.') && text.get(end + 1).is_some_and(u8::is_ascii_digit) {
                end += 1;
                let more = text[end..]
                    .iter()
                    .take_while(|c| c.is_ascii_digit())
                    .count();
                fraction = digits(text, end, more.min(3))? * 10u32.pow(3 - more.min(3) as u32);
                end += more;
            }
            number * 1000 + i64::from(fraction)
        }
        13 => number,
        _ => return None,
    };
    // 2000 to 2100: other long numbers are no times.
    let time = (946_684_800_000..4_102_444_800_000)
        .contains(&millis)
        .then(|| DateTime::from_timestamp_millis(millis))
        .flatten()?;
    Some((time.naive_utc(), end))
}

/// A number at the start of a line is a time when it stands alone: not "1712345678 items".
fn epoch(line: &[u8], at: usize) -> Option<Stamp> {
    let text = line.get(at..)?;
    let (local, end) = epoch_number(text)?;
    let fraction = text[..end].contains(&b'.');
    let alone = match text.get(end) {
        None | Some(b'.') => true,
        // With a fraction, or with 13 digits, it counts nothing.
        Some(b' ' | b'\t') if fraction || end == 13 => true,
        // What a plural follows is a count: "1712345678 items".
        Some(b' ' | b'\t') => token(text, end).is_none_or(|next| {
            !(next.text.len() > 2
                && next.text.ends_with(b"s")
                && next.text.iter().all(u8::is_ascii_lowercase))
        }),
        _ => false,
    };
    alone.then(|| stamped(local, "epoch", at + end))
}

fn time_at(line: &[u8], at: usize, now: DateTime<Utc>) -> Option<Stamp> {
    let at = at + usize::from(matches!(line.get(at), Some(b'[' | b'(' | b'"')));
    match line.get(at)? {
        b'0'..=b'9' => iso(line, at)
            .or_else(|| common_log(line, at))
            .or_else(|| redis(line, at)),
        _ => syslog(line, at, now)
            .or_else(|| apache(line, at))
            .or_else(|| klog(line, at, now).map(|k| k.1)),
    }
}

/// `<PRI>`, and the version that may follow it: the severity and where the line goes on.
fn priority(line: &[u8]) -> (Option<Level>, usize) {
    let found = line
        .iter()
        .take(5)
        .position(|&c| c == b'>')
        .and_then(|end| {
            (line.first() == Some(&b'<') && end > 1).then_some(())?;
            Some((digits(line, 1, end - 1)?, end))
        });
    let Some((number, end)) = found else {
        return (None, 0);
    };
    let level = match number % 8 {
        0..=3 => Level::Error,
        4 => Level::Warning,
        5 | 6 => Level::Info,
        _ => Level::Debug,
    };
    let version = usize::from(line.get(end + 1..end + 3) == Some(b"1 ")) * 2;
    (Some(level), end + 1 + version)
}

/// Where the line goes on after what a container tool puts before it: "web-1  | " of Docker
/// Compose, "[pod/name/container] " of `kubectl logs --prefix`.
fn after_container(line: &[u8], at: usize) -> usize {
    let text = &line[at..line.len().min(at + 200)];
    if text.starts_with(b"[pod/") {
        if let Some(end) = text.iter().position(|&c| c == b']') {
            return (at + end + 2).min(line.len());
        }
    }
    let name = text
        .iter()
        .take_while(|c| c.is_ascii_alphanumeric() || b"-_.".contains(c))
        .count();
    let spaces = text[name..].iter().take_while(|&&c| c == b' ').count();
    match name > 0 && spaces > 0 && text[name + spaces..].starts_with(b"| ") {
        true => at + name + spaces + 2,
        false => at,
    }
}

/// The time at the start of a line, after at most one level or host.
fn leading_time(line: &[u8], now: DateTime<Utc>) -> Option<Stamp> {
    let start = after_container(line, priority(line).1);
    if let Some(found) = epoch(line, start).or_else(|| time_at(line, start, now)) {
        return Some(found);
    }
    let first = token(line, start)?;
    let text = first.text;
    let host = text.iter().any(|c| b"0123456789.-".contains(c))
        && text
            .iter()
            .all(|c| c.is_ascii_alphanumeric() || b"-_.:".contains(c));
    let may_come_first = host || text.starts_with(b"[") || level_token(text, true, false).is_some();
    may_come_first
        .then(|| time_at(line, first.after_space(line), now))
        .flatten()
}

/// The time of a web server's access log, which follows who asked.
fn access_time(line: &[u8]) -> Option<Stamp> {
    let start = after_container(line, 0);
    let head = &line[..line.len().min(start + 300)];
    let open = head.windows(2).position(|w| w == b" [")?;
    if head.get(start..open)?.split(|&c| c == b' ').count() > 5 {
        return None;
    }
    common_log(line, open + 2)
}

/// The value of `name=` outside quotes, for the logfmt lines.
fn field<'a>(line: &'a [u8], names: &[&str]) -> Option<&'a [u8]> {
    let line = &line[..line.len().min(2048)];
    memchr_equals(line)?;
    let mut at = 0;
    let mut quoted = false;
    while at < line.len() {
        match line[at] {
            b'\\' if quoted => at += 1,
            b'"' => quoted = !quoted,
            b'=' if !quoted => {
                let name = line[..at]
                    .rsplit(|&c| c == b' ' || c == b'\t')
                    .next()
                    .unwrap_or_default();
                if names.iter().any(|n| name == n.as_bytes()) {
                    let value = &line[at + 1..];
                    return match value.strip_prefix(b"\"") {
                        Some(inner) => inner.split(|&c| c == b'"').next(),
                        None => value.split(|&c| c == b' ' || c == b'\t').next(),
                    };
                }
            }
            _ => {}
        }
        at += 1;
    }
    None
}

/// Most lines have no `=`: they are not walked through for one.
fn memchr_equals(line: &[u8]) -> Option<()> {
    line.contains(&b'=').then_some(())
}

/// A time that is the value of a field.
fn value_time(value: &[u8], now: DateTime<Utc>) -> Option<Stamp> {
    match epoch_number(value) {
        Some((local, end)) if end == value.len() => Some(stamped(local, "epoch", end)),
        _ => time_at(value, 0, now),
    }
}

fn json_time(value: &serde_json::Value, now: DateTime<Utc>) -> Option<Stamp> {
    let value = ["time", "ts", "timestamp", "@timestamp", "date"]
        .iter()
        .find_map(|name| value.get(*name))?;
    if let Some(text) = value.as_str() {
        return value_time(text.as_bytes(), now);
    }
    let number = value.as_f64()?;
    // Seconds, or milliseconds, since 1970.
    let millis = match number {
        n if (946_684_800.0..4_102_444_800.0).contains(&n) => n * 1000.0,
        n => n,
    };
    let time = (946_684_800_000.0..4_102_444_800_000.0)
        .contains(&millis)
        .then(|| DateTime::from_timestamp_millis(millis as i64))
        .flatten()?;
    Some(stamped(time.naive_utc(), "epoch", 0))
}

fn json_of(line: &[u8]) -> Option<serde_json::Value> {
    if line.first() != Some(&b'{') {
        return None;
    }
    serde_json::from_slice(line).ok()
}

/// The time of a line: at its start, or in its time field. A date in the message is none.
fn stamp(line: &[u8], now: DateTime<Utc>) -> Option<Stamp> {
    if let Some(value) = json_of(line) {
        return json_time(&value, now);
    }
    leading_time(line, now)
        .or_else(|| access_time(line))
        .or_else(|| {
            let value = field(line, &["time", "ts", "timestamp", "@timestamp", "date"])?;
            value_time(value, now)
        })
}

/// The time in UTC, and whether its year had to be taken from today's date.
fn time_of(line: &[u8], now: DateTime<Utc>) -> Option<(DateTime<Utc>, bool)> {
    let line = without_codes(line);
    let found = stamp(&line, now)?;
    let guessed = matches!(found.kind, "syslog" | "klog");
    Some((
        Utc.from_utc_datetime(&(found.local - found.offset)),
        guessed,
    ))
}

/// The time of a line as its clock says it, with no offset applied, and which kind it is.
pub(crate) fn written_time(
    line: &[u8],
    now: DateTime<Utc>,
) -> Option<(DateTime<Utc>, &'static str)> {
    let found = stamp(line, now)?;
    Some((Utc.from_utc_datetime(&found.local), found.kind))
}

/// Takes the colour and title codes of terminals out.
pub(crate) fn without_codes(line: &[u8]) -> Cow<'_, [u8]> {
    if !line.contains(&0x1b) {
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

#[derive(Clone, Copy, Debug)]
pub(crate) enum Level {
    Error,
    Warning,
    Info,
    Debug,
    Other,
}

/// The level a word names, in any spelling.
fn level_word(word: &[u8]) -> Option<Level> {
    const WORDS: [(&[&str], Level); 4] = [
        (
            &[
                "error", "err", "severe", "fatal", "critical", "crit", "emerg", "alert", "panic",
            ],
            Level::Error,
        ),
        (&["warn", "warning"], Level::Warning),
        (&["info", "notice"], Level::Info),
        (&["debug", "trace", "fine"], Level::Debug),
    ];
    WORDS.iter().find_map(|(words, level)| {
        words
            .iter()
            .any(|w| word.eq_ignore_ascii_case(w.as_bytes()))
            .then_some(*level)
    })
}

/// A part of a line between blanks; a bracket with blanks in it is one.
#[derive(Clone, Copy)]
struct Token<'a> {
    text: &'a [u8],
    end: usize,
    /// Set apart by a tab, as zap and Lambda write their columns.
    tabbed: bool,
}

impl Token<'_> {
    fn after_space(&self, line: &[u8]) -> usize {
        let blank = line[self.end..]
            .iter()
            .take_while(|&&c| c == b' ' || c == b'\t')
            .count();
        self.end + blank
    }
}

fn token(line: &[u8], at: usize) -> Option<Token<'_>> {
    let blank = line
        .get(at..)?
        .iter()
        .take_while(|&&c| c == b' ' || c == b'\t')
        .count();
    let start = at + blank;
    let rest = line.get(start..).filter(|r| !r.is_empty())?;
    let closing = match rest[0] {
        b'[' => Some(b']'),
        b'(' => Some(b')'),
        b'<' => Some(b'>'),
        _ => None,
    };
    let closed = closing.and_then(|c| rest.iter().take(80).position(|&b| b == c));
    let from = closed.map_or(0, |n| n + 1);
    let length = from
        + rest[from..]
            .iter()
            .take_while(|&&c| c != b' ' && c != b'\t')
            .count();
    let end = start + length;
    Some(Token {
        text: &line[start..end],
        end,
        tabbed: line.get(end) == Some(&b'\t'),
    })
}

/// The level that this part of a line names where a level stands. `direct`: nothing but the
/// time is before it, so the common words count in any spelling; further on it has to look like a
/// level.
fn level_token(text: &[u8], direct: bool, tabbed: bool) -> Option<Level> {
    let bracketed = matches!(text.first(), Some(b'[' | b'(' | b'<'));
    let from = text
        .iter()
        .position(u8::is_ascii_alphanumeric)
        .unwrap_or(text.len());
    let to = text
        .iter()
        .rposition(u8::is_ascii_alphanumeric)
        .map_or(from, |n| n + 1);
    let mut word = &text[from..to];
    let mut colon = text[to..].contains(&b':');
    if bracketed {
        // "[core:error]" of Apache.
        word = word.rsplit(|&c| c == b':').next().unwrap_or(word);
    } else if let Some(at) = word.iter().position(|&c| c == b':') {
        // "ERROR:root:message" of Python.
        word = &word[..at];
        colon = true;
    }
    if colon {
        // "production.ERROR:" of Laravel.
        word = word.rsplit(|&c| c == b'.').next().unwrap_or(word);
    }
    // PostgreSQL's own.
    if word == b"LOG" && colon {
        return Some(Level::Info);
    }
    let level = level_word(word)?;
    let shouted = word.iter().all(u8::is_ascii_uppercase);
    let common = [
        "error", "warn", "warning", "info", "debug", "fatal", "trace", "critical", "panic",
    ]
    .iter()
    .any(|w| word.eq_ignore_ascii_case(w.as_bytes()));
    (shouted || bracketed || colon || ((direct || tabbed) && common)).then_some(level)
}

/// What may stand between a time and the level: a thread, a process, a host, an id.
fn between(line: &[u8], part: Token, before: &[u8]) -> bool {
    let text = part.text;
    let next = token(line, part.end);
    let name = text
        .iter()
        .all(|c| c.is_ascii_alphanumeric() || b"-_.$".contains(c));
    matches!(text.first(), Some(b'[' | b'(' | b'<' | b'+'))
        || text.iter().all(u8::is_ascii_digit)
        || [&b"-"[..], b"--", b"---", b"|", b":", b"stdout", b"stderr", b"F", b"P"].contains(&text)
        // A zone: "UTC".
        || (2..=5).contains(&text.len()) && text.iter().all(u8::is_ascii_uppercase)
        // A request id.
        || text.len() >= 8 && text.iter().all(|c| c.is_ascii_hexdigit() || *c == b'-')
        || text.contains(&b'@')
        || text.contains(&b'=')
        // "program[pid]:".
        || text.ends_with(b":") && text.contains(&b'[')
        // A host before it.
        || name && next.is_some_and(|n| n.text.ends_with(b"]:"))
        // "- module.name -" of Python.
        || name && before == b"-" && next.is_some_and(|n| n.text == b"-")
}

/// The level after the time, from `at` on.
fn level_after(line: &[u8], mut at: usize, kind: Option<&str>) -> Option<Level> {
    let mut before: &[u8] = b"";
    // After a syslog time: a host and the program's tag.
    if kind == Some("syslog") {
        let host = token(line, at)?;
        if level_token(host.text, true, host.tabbed).is_none() {
            at = host.end;
            let tag = token(line, at)?;
            if tag.text.ends_with(b":") && level_token(tag.text, false, false).is_none() {
                at = tag.end;
                before = tag.text;
            }
        }
    }
    for n in 0..8 {
        let part = token(line, at)?;
        if let Some(level) = level_token(part.text, n == 0 && before.is_empty(), part.tabbed) {
            return Some(level);
        }
        if kind == Some("redis") {
            match part.text {
                b"#" => return Some(Level::Warning),
                b"*" | b"-" => return Some(Level::Info),
                b"." => return Some(Level::Debug),
                _ => {}
            }
        }
        if !between(line, part, before) {
            return None;
        }
        before = part.text;
        at = part.end;
    }
    None
}

/// The status of a request in the common log format.
fn access_level(line: &[u8], after: usize) -> Option<Level> {
    let rest = line.get(after..)?;
    let open = after + rest.iter().position(|&c| c == b'"')? + 1;
    let close = open + line.get(open..)?.windows(2).position(|w| w == b"\" ")?;
    Some(match digits(line, close + 2, 3)? {
        500..=599 => Level::Error,
        400..=499 => Level::Warning,
        _ => Level::Info,
    })
}

/// The `level` or `severity` of a line of JSON.
fn json_level(value: &serde_json::Value) -> Option<Level> {
    let field = ["level", "lvl", "severity", "loglevel", "log.level"]
        .iter()
        .find_map(|name| value.get(*name))
        .or_else(|| value.get("log")?.get("level"));
    match field {
        Some(field) => field_level(field),
        // Docker writes the line of the program as a text.
        None => Some(level_of(value.get("log")?.as_str()?.as_bytes())),
    }
}

/// What the value of such a field says.
pub(crate) fn field_level(field: &serde_json::Value) -> Option<Level> {
    if let Some(number) = field.as_u64() {
        // As bunyan and pino write them.
        return Some(match number {
            50.. => Level::Error,
            40..=49 => Level::Warning,
            30..=39 => Level::Info,
            _ => Level::Debug,
        });
    }
    Some(level_word(field.as_str()?.as_bytes()).unwrap_or(Level::Other))
}

/// The level where a level stands: a field of JSON or logfmt, or a word after the time and what
/// usually stands between. Never a word of the message.
pub(crate) fn level_of(line: &[u8]) -> Level {
    let line = without_codes(line);
    let line = line.strip_suffix(b"\n").unwrap_or(&line);
    let line = line.strip_suffix(b"\r").unwrap_or(line);
    if let Some(value) = json_of(line) {
        return json_level(&value).unwrap_or(Level::Other);
    }
    if let Some(value) = field(line, &["level", "lvl", "severity", "loglevel"]) {
        return level_word(value).unwrap_or(Level::Other);
    }
    let (severity, start) = priority(line);
    if let Some(level) = severity {
        return level;
    }
    let start = after_container(line, start);
    let now = Utc::now();
    if let Some((level, _)) = klog(line, start, now) {
        return level;
    }
    if let Some(level) = access_time(line).and_then(|t| access_level(line, t.end)) {
        return level;
    }
    // A line that goes on from the one before names no level of its own.
    if matches!(line.first(), Some(b' ' | b'\t')) {
        return Level::Other;
    }
    let first = token(line, start).and_then(|t| level_token(t.text, true, t.tabbed));
    if let Some(level) = first {
        return level;
    }
    let time = leading_time(line, now);
    let said = time.as_ref().map_or(start, |t| t.end);
    let found = match time {
        Some(time) => {
            let closed = usize::from(matches!(
                line.get(time.end),
                Some(b']' | b')' | b'"' | b',')
            ));
            level_after(line, time.end + closed, Some(time.kind))
        }
        // Without a time, or with one that is not recognised: a clock alone, a day and a month
        // in an order that is not certain.
        None => {
            let mut at = start;
            while let Some(part) = token(line, at).filter(|p| {
                p.text.first().is_some_and(u8::is_ascii_digit)
                    && p.text.iter().all(|c| b"0123456789:./-,".contains(c))
            }) {
                at = part.end;
            }
            level_after(line, at, None)
        }
    };
    if let Some(level) = found {
        return level;
    }
    // What a program says when it dies, with no level at all.
    let crash: [&[u8]; 4] = [
        b"Exception in thread",
        b"Traceback (most recent call last)",
        b"panic:",
        b"fatal error:",
    ];
    let said = line.get(said..).unwrap_or_default().trim_ascii_start();
    match crash.iter().any(|c| said.starts_with(c)) {
        true => Level::Error,
        false => Level::Other,
    }
}

/// Lines that say error and warning, or `None` when the time ran out.
fn count(mut file: File, until: Instant, cancel: &AtomicBool) -> Option<(u32, u32)> {
    let mut buffer = vec![0; 64 * 1024];
    let mut line = Vec::new();
    let (mut errors, mut warnings) = (0u32, 0u32);
    let mut take = |line: &mut Vec<u8>| {
        match level_of(line) {
            Level::Error => errors = errors.saturating_add(1),
            Level::Warning => warnings = warnings.saturating_add(1),
            _ => {}
        }
        line.clear();
    };
    loop {
        if Instant::now() >= until || cancel.load(Ordering::SeqCst) {
            return None;
        }
        let n = file.read(&mut buffer).unwrap_or(0);
        if n == 0 {
            break;
        }
        for piece in buffer[..n].split_inclusive(|&c| c == b'\n') {
            let room = LINE.saturating_sub(line.len());
            line.extend_from_slice(&piece[..piece.len().min(room)]);
            if piece.ends_with(b"\n") {
                take(&mut line);
            }
        }
    }
    if !line.is_empty() {
        take(&mut line);
    }
    Some((errors, warnings))
}

/// The folder of a file, two levels of it at most.
fn folder_of(file: &Written) -> String {
    let above = &file.parts[..file.parts.len().saturating_sub(1)];
    match above.len() {
        0 => ".".into(),
        n => above[..n.min(2)].join("/"),
    }
}

/// Fills what the summary and the card show.
pub(crate) fn fill(bundle: &mut Bundle, root: &Dir, files: &[Written], cancel: &AtomicBool) {
    let mut folders: BTreeMap<String, (u32, u64)> = BTreeMap::new();
    for file in files {
        let folder = folders.entry(folder_of(file)).or_default();
        folder.0 += 1;
        folder.1 += file.bytes;
    }
    bundle.folders = folders
        .into_iter()
        .map(|(path, (files, bytes))| BundleFolder { path, files, bytes })
        .collect();
    bundle.folders.sort_by(|a, b| b.bytes.cmp(&a.bytes));
    bundle.folders.truncate(FOLDERS);
    let mut largest: Vec<&Written> = files.iter().collect();
    largest.sort_by(|a, b| b.bytes.cmp(&a.bytes));
    bundle.largest = largest
        .iter()
        .take(SHOWN)
        .map(|f| BundleFile {
            path: f.path(),
            bytes: f.bytes,
        })
        .collect();

    let mut year_guessed = false;
    with_low_disk_priority(|| {
        let until = Instant::now() + COUNTING;
        let now = Utc::now();
        let mut texts = Vec::new();
        let mut guessed = false;
        for file in files {
            if Instant::now() >= until || cancel.load(Ordering::SeqCst) {
                break;
            }
            let Some(open) = open(root, file) else {
                continue;
            };
            let head = read_at(&open, 0, file.bytes.min(ENDS));
            if head.contains(&0) {
                continue;
            }
            let start = file.bytes.saturating_sub(ENDS);
            let tail = match start {
                0 => Vec::new(),
                _ => read_at(&open, start, ENDS),
            };
            // The first line of the tail may be cut in the middle.
            let lines = head
                .split(|&c| c == b'\n')
                .chain(tail.split(|&c| c == b'\n').skip(1));
            for (time, no_year) in lines.filter_map(|line| time_of(line, now)) {
                guessed |= no_year;
                bundle.from = Some(bundle.from.map_or(time, |t| t.min(time)));
                bundle.to = Some(bundle.to.map_or(time, |t| t.max(time)));
            }
            texts.push(file);
        }
        let mut done = 0;
        for file in &texts {
            let counted = open(root, file).and_then(|f| count(f, until, cancel));
            let Some((errors, warnings)) = counted else {
                break;
            };
            done += 1;
            if errors + warnings > 0 {
                bundle.errors.push(BundleErrors {
                    path: file.path(),
                    errors,
                    warnings,
                });
                bundle
                    .errors
                    .sort_by(|a, b| (b.errors, b.warnings).cmp(&(a.errors, a.warnings)));
                bundle.errors.truncate(SHOWN);
            }
        }
        year_guessed = guessed;
        if done < texts.len() || Instant::now() >= until {
            bundle.counted = Some(BundleCounted {
                done: done as u32,
                total: texts.len() as u32,
            });
        }
    });
    bundle.notes = vec![READABLE.into()];
    if year_guessed {
        bundle.notes.push(NO_YEAR.into());
    }
    if bundle.from.is_none() {
        bundle
            .notes
            .push("No times were recognised in the files.".into());
    }
}

/// A name of the archive as a code span that nothing inside it can end.
fn code(text: &str) -> String {
    let text = plain(text);
    let mut run = 0;
    let longest = text.chars().fold(0, |longest, c| {
        run = if c == '`' { run + 1 } else { 0 };
        longest.max(run)
    });
    let fence = "`".repeat(longest + 1);
    match text.starts_with('`') || text.ends_with('`') {
        true => format!("{fence} {text} {fence}"),
        false => format!("{fence}{text}{fence}"),
    }
}

pub(crate) fn markdown(bundle: &Bundle) -> String {
    let mut out = format!(
        "# Log bundle {}\n\n{} files, {}.\n",
        code(&bundle.name),
        thousands(bundle.files.into()),
        size(bundle.bytes)
    );
    let time = |t: DateTime<Utc>| t.format("%Y-%m-%d %H:%M:%S UTC").to_string();
    if let (Some(from), Some(to)) = (bundle.from, bundle.to) {
        let _ = writeln!(out, "Times in the files: {} to {}.", time(from), time(to));
    }
    if let Some(stopped) = &bundle.stopped {
        let _ = writeln!(out, "Not complete: {}.", plain(stopped));
    }
    out.push_str("\nThe names below come from the archive.\n\n## Folders\n\n");
    for f in &bundle.folders {
        let _ = writeln!(
            out,
            "- {}: {} files, {}",
            code(&f.path),
            f.files,
            size(f.bytes)
        );
    }
    if !bundle.errors.is_empty() {
        out.push_str("\n## Lines that say error or warning\n\n");
        for e in &bundle.errors {
            let _ = writeln!(
                out,
                "- {}: {} errors, {} warnings",
                code(&e.path),
                e.errors,
                e.warnings
            );
        }
    }
    if let Some(c) = &bundle.counted {
        let _ = writeln!(out, "\nCounted in {} of {} files.", c.done, c.total);
    }
    out.push_str("\n## Largest files\n\n");
    for f in &bundle.largest {
        let _ = writeln!(out, "- {}: {}", code(&f.path), size(f.bytes));
    }
    let notes: Vec<&String> = bundle.notes.iter().filter(|n| *n != READABLE).collect();
    if !notes.is_empty() {
        out.push_str("\n## Notes\n\n");
        for note in notes {
            let _ = writeln!(out, "- {note}");
        }
    }
    if !bundle.left_out.is_empty() {
        out.push_str("\n## Left out\n\n");
        for l in &bundle.left_out {
            let why = match l.reason {
                switchyard_proto::bundle::LeftOutReason::LeavesFolder => "would leave the folder",
                switchyard_proto::bundle::LeftOutReason::Link => "a link",
                switchyard_proto::bundle::LeftOutReason::NotAFile => "not a file",
                switchyard_proto::bundle::LeftOutReason::TooDeep => "too deep",
                switchyard_proto::bundle::LeftOutReason::OverLimit => "over a limit",
                switchyard_proto::bundle::LeftOutReason::ArchiveInside => {
                    "an archive inside, not unpacked"
                }
                switchyard_proto::bundle::LeftOutReason::Unreadable => "unreadable",
            };
            let names: Vec<String> = l.names.iter().map(|n| code(n)).collect();
            let _ = writeln!(out, "- {why} ({}): {}", l.count, names.join(", "));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Real shapes of lines: the time in UTC ("-" when none is to be found), and the level
    /// (E error, W warning, I info, D debug, - none).
    const LINES: &[(&str, &str, &str)] = &[
        // nginx
        (
            r#"10.0.0.1 - - [01/Mar/2026:10:11:29 +0100] "GET /error HTTP/1.1" 200 12 "-" "curl""#,
            "03-01 09:11:29",
            "I",
        ),
        (
            r#"10.0.0.1 - bob [01/Mar/2026:10:11:29 +0000] "GET / HTTP/1.1" 502 1"#,
            "03-01 10:11:29",
            "E",
        ),
        (
            r#"10.0.0.1 - - [01/Mar/2026:10:11:29 +0000] "GET /warn HTTP/2.0" 404 1"#,
            "03-01 10:11:29",
            "W",
        ),
        (
            "2026/03/01 10:11:17 [error] 1234#0: *1 open() failed",
            "03-01 10:11:17",
            "E",
        ),
        (
            "2026/03/01 10:11:18 [crit] 1234#0: SSL_do_handshake() failed",
            "03-01 10:11:18",
            "E",
        ),
        (
            "2026/03/01 10:11:18 [warn] 1234#0: an upstream response is buffered",
            "03-01 10:11:18",
            "W",
        ),
        // Apache
        (
            "[Sun Mar 01 10:11:44.123456 2026] [core:error] [pid 1] [client 1.2.3.4] AH00126",
            "03-01 10:11:44",
            "E",
        ),
        (
            "[Sun Mar 01 10:11:44.123 2026] [mpm_event:notice] [pid 1:tid 2] AH00489",
            "03-01 10:11:44",
            "I",
        ),
        // syslog, old and new, journald
        (
            "Mar  1 10:11:27 host sshd[1]: Failed password for error from 1.2.3.4",
            "03-01 10:11:27",
            "-",
        ),
        (
            "Mar 11 10:11:28 host app[2]: ERROR something broke",
            "03-11 10:11:28",
            "E",
        ),
        ("<34>Mar 11 10:11:28 host su: auth", "03-11 10:11:28", "E"),
        (
            "<165>1 2026-03-01T10:11:12.003Z host app 111 ID47 - message about an error",
            "03-01 10:11:12",
            "I",
        ),
        (
            "2026-03-01T10:11:12+0200 host prog[1]: warning: low on disk",
            "03-01 08:11:12",
            "W",
        ),
        (
            "Mar 01 10:11:12 host systemd[1]: Started Error Reporting Service.",
            "03-01 10:11:12",
            "-",
        ),
        // klog
        (
            "I0301 10:11:38.123456       1 klog.go:1] an error was handled",
            "03-01 10:11:38",
            "I",
        ),
        (
            "E0301 10:11:39.123456 1 controller.go:2] sync failed",
            "03-01 10:11:39",
            "E",
        ),
        ("W0301 10:11:39.123456 1 a.go:2] x", "03-01 10:11:39", "W"),
        ("F0301 10:11:39.123456 1 a.go:2] x", "03-01 10:11:39", "E"),
        // Docker and Kubernetes
        (
            r#"{"log":"2026-03-01 10:11:00 ERROR db gone\n","stream":"stderr","time":"2026-03-01T10:11:12.5Z"}"#,
            "03-01 10:11:12",
            "E",
        ),
        (
            "2026-03-01T10:11:41.123456789Z stderr F ERROR container runtime",
            "03-01 10:11:41",
            "E",
        ),
        (
            "web-1  | 2026-03-01 10:11:41 ERROR compose",
            "03-01 10:11:41",
            "E",
        ),
        (
            "[pod/api-7d9/api] 2026-03-01T10:11:41Z WARN kubectl",
            "03-01 10:11:41",
            "W",
        ),
        // Java
        (
            "2026-03-01 10:11:12,345 [main] ERROR c.e.Foo - boom",
            "03-01 10:11:12",
            "E",
        ),
        (
            "2026-03-01 10:11:12.345  INFO 123 --- [app] [main] c.e.F : no errors",
            "03-01 10:11:12",
            "I",
        ),
        (
            "2026-03-01T10:11:12.345+02:00 DEBUG 123 --- [main] c.e.F : error handler",
            "03-01 08:11:12",
            "D",
        ),
        ("10:11:37.123 [main] WARN  c.e.Foo - clock only", "-", "W"),
        (
            "2026-03-01 10:11:20 SEVERE java util logging",
            "03-01 10:11:20",
            "E",
        ),
        (
            "Exception in thread \"main\" java.lang.NullPointerException",
            "-",
            "E",
        ),
        (
            "java.lang.IllegalStateException: ERROR not indented, no time",
            "-",
            "-",
        ),
        ("    at com.example.Foo(Foo.java:10) ERROR", "-", "-"),
        (
            "Caused by: order of 2026-01-01 00:00:00 was not found",
            "-",
            "-",
        ),
        // Python
        (
            "2026-03-01 10:11:12,345 - worker.tasks - ERROR - boom",
            "03-01 10:11:12",
            "E",
        ),
        ("ERROR:root:no time at all", "-", "E"),
        ("Traceback (most recent call last):", "-", "E"),
        // Go and zap
        (
            "2026/03/01 10:11:17 listening, error budget 3",
            "03-01 10:11:17",
            "-",
        ),
        (
            "2026-03-01T10:11:12.345Z\tINFO\tsrv/main.go:12\tretry after error",
            "03-01 10:11:12",
            "I",
        ),
        (
            "2026-03-01T10:11:12.345Z\terror\tsrv/main.go:12\tfailed",
            "03-01 10:11:12",
            "E",
        ),
        ("panic: runtime error: index out of range", "-", "E"),
        (
            "2026-03-01 10:11:25 fatal error: all goroutines are asleep",
            "03-01 10:11:25",
            "E",
        ),
        (
            r#"{"level":"error","ts":1772359890.5,"msg":"x"}"#,
            "03-01 10:11:30",
            "E",
        ),
        (
            r#"{"level":"info","date":"2026-03-01T10:00:00Z","msg":"no error"}"#,
            "03-01 10:00:00",
            "I",
        ),
        (
            r#"{"severity":"WARNING","timestamp":"2026-03-01T10:00:00Z","message":"error"}"#,
            "03-01 10:00:00",
            "W",
        ),
        (
            r#"{"@timestamp":"2026-03-01T10:00:00Z","log.level":"error","message":"x"}"#,
            "03-01 10:00:00",
            "E",
        ),
        (r#"{"msg":"error at 2026-03-01T10:00:00Z"}"#, "-", "-"),
        // logfmt
        (
            r#"time="2026-03-01T10:11:42Z" level=error msg="logfmt""#,
            "03-01 10:11:42",
            "E",
        ),
        (
            r#"ts=2026-03-01T10:11:42Z caller=a.go lvl=info msg="set level=error""#,
            "03-01 10:11:42",
            "I",
        ),
        // PostgreSQL, MySQL, Redis
        (
            "2026-03-01 10:11:12.123 UTC [123] ERROR:  relation does not exist",
            "03-01 10:11:12",
            "E",
        ),
        (
            "2026-03-01 10:11:12.123 UTC [123] app@db LOG:  statement: select 'error'",
            "03-01 10:11:12",
            "I",
        ),
        (
            "2026-03-01T10:11:12.123456Z 0 [Warning] [MY-000000] [Server] error log",
            "03-01 10:11:12",
            "W",
        ),
        (
            "1234:M 01 Mar 2026 10:11:12.123 # WARNING overcommit",
            "03-01 10:11:12",
            "W",
        ),
        (
            "1234:M 01 Mar 2026 10:11:12.123 * Ready to accept connections",
            "03-01 10:11:12",
            "I",
        ),
        // CloudWatch
        (
            "2026-03-01T10:11:12.345Z\t8f3c2a1b-1111-2222-3333-444455556666\tERROR\tInvoke Error",
            "03-01 10:11:12",
            "E",
        ),
        (
            "[ERROR]\t2026-03-01T10:11:12.345Z\t8f3c2a1b-1111 boom",
            "03-01 10:11:12",
            "E",
        ),
        ("START RequestId: 8f3c2a1b Version: $LATEST", "-", "-"),
        // Laravel, and words that are no level
        (
            "[2026-03-01 10:11:40] production.ERROR: laravel",
            "03-01 10:11:40",
            "E",
        ),
        (
            "2026-03-01 10:11:13,345 INFO GET /api/error 200 ok",
            "03-01 10:11:13",
            "I",
        ),
        (
            "2026-03-01 10:11:14 INFO no error occurred, 0 warnings",
            "03-01 10:11:14",
            "I",
        ),
        (
            r#"2026-03-01 10:11:15 level=info msg="retry after error""#,
            "03-01 10:11:15",
            "I",
        ),
        (
            "2026-03-01 10:11:16 DEBUG error handler registered",
            "03-01 10:11:16",
            "D",
        ),
        (
            "2026-03-01 10:11:16 request to /error failed with ERROR",
            "03-01 10:11:16",
            "-",
        ),
        ("\u{1b}[31mERROR\u{1b}[0m coloured", "-", "E"),
        // Times
        ("2026-03-01 10:11 ERROR no seconds", "03-01 10:11:00", "E"),
        ("01/03/2026 10:11:36 ERROR day or month first", "-", "E"),
        ("10:11:37.123 ERROR clock only", "-", "E"),
        (
            "Sun Mar  1 10:11:43 2026 ERROR ctime",
            "03-01 10:11:43",
            "E",
        ),
        ("completed backup 2026-01-01 00:00:00", "-", "-"),
        ("1772359890 ERROR epoch seconds", "03-01 10:11:30", "E"),
        (
            "1772359890.123 456 10.0.0.1 TCP_MISS/200",
            "03-01 10:11:30",
            "-",
        ),
        ("1772359890123 INFO epoch millis", "03-01 10:11:30", "I"),
        ("1772359890", "03-01 10:11:30", "-"),
        ("1712345678 items were counted", "-", "-"),
        ("1772359890 started", "03-01 10:11:30", "-"),
    ];

    #[test]
    fn the_time_and_level_of_real_lines() {
        let now = Utc.with_ymd_and_hms(2026, 3, 15, 12, 0, 0).unwrap();
        let wrong: Vec<String> = LINES
            .iter()
            .filter_map(|&(line, time, level)| {
                let found = time_of(line.as_bytes(), now)
                    .map_or("-".into(), |t| t.0.format("%m-%d %H:%M:%S").to_string());
                let said = match level_of(line.as_bytes()) {
                    Level::Error => "E",
                    Level::Warning => "W",
                    Level::Info => "I",
                    Level::Debug => "D",
                    Level::Other => "-",
                };
                (found != time || said != level).then(|| format!("{line}\n    {found} {said}"))
            })
            .collect();
        assert!(wrong.is_empty(), "{}:\n{}", wrong.len(), wrong.join("\n"));
    }
}
