//! What is in an unpacked bundle: folders, times, lines that say error or warning. Everything read
//! here is text of a stranger: it is counted and named, never followed.

use crate::bundle::{plain, size, thousands, Written};
use crate::copies::with_low_disk_priority;
use crate::safeio::Dir;
use chrono::{DateTime, Datelike, NaiveDate, NaiveDateTime, TimeZone, Utc};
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

/// "09:14:02" at `at`, on a day.
fn clock(text: &[u8], at: usize, day: NaiveDate) -> Option<NaiveDateTime> {
    let sep = |i: usize| text.get(at + i) == Some(&b':');
    if !(sep(2) && sep(5)) {
        return None;
    }
    day.and_hms_opt(
        digits(text, at, 2)?,
        digits(text, at + 3, 2)?,
        digits(text, at + 6, 2)?,
    )
}

/// "Z", "+02:00" or "+0200" at `at`; without one the time is taken as UTC.
fn zoned(text: &[u8], at: usize, local: NaiveDateTime) -> DateTime<Utc> {
    let sign = match text.get(at) {
        Some(b'+') => 1,
        Some(b'-') => -1,
        _ => 0,
    };
    let minutes = digits(text, at + 1, 2).and_then(|hours| {
        let colon = usize::from(text.get(at + 3) == Some(&b':'));
        Some(hours * 60 + digits(text, at + 3 + colon, 2)?)
    });
    let offset = chrono::Duration::minutes(i64::from(sign) * i64::from(minutes.unwrap_or(0)));
    Utc.from_utc_datetime(&(local - offset))
}

/// What is made of a clock and the offset written after it.
type Zone = fn(&[u8], usize, NaiveDateTime) -> DateTime<Utc>;

/// 2026-03-01T10:11:12.345+02:00, with a space in place of the T too.
fn iso(line: &[u8], zone_of: Zone) -> Option<DateTime<Utc>> {
    (0..line.len().min(200).saturating_sub(18)).find_map(|at| {
        let t = &line[at..];
        if !(t[4] == b'-' && t[7] == b'-' && matches!(t[10], b'T' | b' ')) {
            return None;
        }
        let year = digits(t, 0, 4)? as i32;
        let day = NaiveDate::from_ymd_opt(year, digits(t, 5, 2)?, digits(t, 8, 2)?)?;
        let local = clock(t, 11, day)?;
        let mut zone = 19;
        if matches!(t.get(zone), Some(b'.' | b',')) {
            zone += 1;
            zone += t[zone..].iter().take_while(|c| c.is_ascii_digit()).count();
        }
        Some(zone_of(t, zone, local))
    })
}

fn month(name: &[u8]) -> Option<u32> {
    const MONTHS: [&[u8]; 12] = [
        b"Jan", b"Feb", b"Mar", b"Apr", b"May", b"Jun", b"Jul", b"Aug", b"Sep", b"Oct", b"Nov",
        b"Dec",
    ];
    MONTHS.iter().position(|m| *m == name).map(|i| i as u32 + 1)
}

/// [24/Feb/2026:09:14:02 +0100] of web servers.
fn common_log(line: &[u8], zone_of: Zone) -> Option<DateTime<Utc>> {
    (0..line.len().min(300).saturating_sub(21)).find_map(|at| {
        let t = &line[at..];
        if !(t[0] == b'[' && t[3] == b'/' && t[7] == b'/' && t[12] == b':') {
            return None;
        }
        let year = digits(t, 8, 4)? as i32;
        let day = NaiveDate::from_ymd_opt(year, month(&t[4..7])?, digits(t, 1, 2)?)?;
        let local = clock(t, 13, day)?;
        Some(zone_of(t, 22, local))
    })
}

/// "Dec 24 09:14:02". It names no year: this one, or the last one for a day still to come.
fn syslog(line: &[u8], now: DateTime<Utc>) -> Option<DateTime<Utc>> {
    let line = match line.first() {
        Some(b'<') => &line[line.iter().position(|&c| c == b'>')? + 1..],
        _ => line,
    };
    if line.len() < 15 || line[3] != b' ' || line[6] != b' ' {
        return None;
    }
    let month = month(&line[..3])?;
    let day = match line[4] {
        b' ' => digits(line, 5, 1)?,
        _ => digits(line, 4, 2)?,
    };
    let in_year = |year| {
        let local = clock(line, 7, NaiveDate::from_ymd_opt(year, month, day)?)?;
        Some(Utc.from_utc_datetime(&local))
    };
    let time = in_year(now.year())?;
    match time > now + chrono::Duration::days(1) {
        true => in_year(now.year() - 1),
        false => Some(time),
    }
}

/// Seconds or milliseconds since 1970 at the start of a line.
fn epoch(line: &[u8]) -> Option<DateTime<Utc>> {
    let count = line
        .iter()
        .take(14)
        .take_while(|c| c.is_ascii_digit())
        .count();
    let text = std::str::from_utf8(&line[..count]).ok()?;
    let millis = match count {
        10 => text.parse::<i64>().ok()? * 1000,
        13 => text.parse::<i64>().ok()?,
        _ => return None,
    };
    // 2000 to 2100: other long numbers are no times.
    (946_684_800_000..4_102_444_800_000)
        .contains(&millis)
        .then(|| DateTime::from_timestamp_millis(millis))
        .flatten()
}

fn time_of(line: &[u8], now: DateTime<Utc>) -> Option<DateTime<Utc>> {
    epoch(line)
        .or_else(|| syslog(line, now))
        .or_else(|| common_log(line, zoned))
        .or_else(|| iso(line, zoned))
}

/// The time of a line as its clock says it, with no offset applied, and which kind it is.
pub(crate) fn written_time(
    line: &[u8],
    now: DateTime<Utc>,
) -> Option<(DateTime<Utc>, &'static str)> {
    let written: Zone = |_, _, local| Utc.from_utc_datetime(&local);
    epoch(line)
        .map(|t| (t, "epoch"))
        .or_else(|| syslog(line, now).map(|t| (t, "syslog")))
        .or_else(|| common_log(line, written).map(|t| (t, "common_log")))
        .or_else(|| iso(line, written).map(|t| (t, "iso")))
}

#[derive(Clone, Copy)]
pub(crate) enum Level {
    Error,
    Warning,
    Info,
    Debug,
    Other,
}

fn level_word(word: &[u8]) -> Option<Level> {
    let is = |w: &str| word.eq_ignore_ascii_case(w.as_bytes());
    if is("error") || is("fatal") || is("critical") {
        Some(Level::Error)
    } else if is("warn") || is("warning") {
        Some(Level::Warning)
    } else if is("info") {
        Some(Level::Info)
    } else if is("debug") || is("trace") {
        Some(Level::Debug)
    } else {
        None
    }
}

/// The `level` or `severity` of a line of JSON, which says more than the words in its message.
fn json_level(line: &[u8]) -> Option<Level> {
    if line.first() != Some(&b'{') {
        return None;
    }
    let value: serde_json::Value = serde_json::from_slice(line).ok()?;
    let field = value.get("level").or_else(|| value.get("severity"))?;
    field_level(field)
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
    let word = field.as_str()?;
    Some(level_word(word.as_bytes()).unwrap_or(Level::Other))
}

pub(crate) fn level_of(line: &[u8]) -> Level {
    if let Some(level) = json_level(line) {
        return level;
    }
    let mut found = Level::Other;
    for word in line.split(|c| !(c.is_ascii_alphanumeric() || *c == b'_')) {
        match level_word(word) {
            Some(Level::Error) => return Level::Error,
            Some(Level::Warning) => found = Level::Warning,
            Some(Level::Info) if !matches!(found, Level::Warning) => found = Level::Info,
            Some(Level::Debug) if matches!(found, Level::Other) => found = Level::Debug,
            Some(_) => {}
            None => {}
        }
    }
    found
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
            Level::Info | Level::Debug | Level::Other => {}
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

    with_low_disk_priority(|| {
        let until = Instant::now() + COUNTING;
        let now = Utc::now();
        let mut texts = Vec::new();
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
            for time in lines.filter_map(|line| time_of(line, now)) {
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
        if done < texts.len() || Instant::now() >= until {
            bundle.counted = Some(BundleCounted {
                done: done as u32,
                total: texts.len() as u32,
            });
        }
    });
    bundle.notes = vec![READABLE.into()];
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
