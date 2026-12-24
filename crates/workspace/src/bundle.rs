//! Log bundles (docs/api.md, "Log bundles"): an archive from outside is unpacked into
//! `.switchyard/bundles/NAME/` of an agent's folder, on the computer the agent runs on.
//!
//! The archive is never trusted: not its names, not the kinds of its entries, not the sizes its
//! headers declare. Nothing is written but below the bundle's own folder, opened without following
//! a link, and every limit counts the bytes as they are written.

use crate::bundle_summary as summary;
use crate::bundle_zip::{self as zip, Span};
use crate::safeio::Dir;
use crate::WorkspaceError;
use flate2::read::{DeflateDecoder, MultiGzDecoder};
use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::ffi::CString;
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use switchyard_proto::bundle::{Bundle, BundleState, LeftOut, LeftOutReason};
use unicode_normalization::UnicodeNormalization;

/// The largest archive.
pub const ARCHIVE_BYTES: u64 = 1 << 30;
/// Free disk that must remain beside the size of the archive.
const SPARE_DISK: u64 = 1 << 30;
/// The most parts of a path.
const DEPTH: usize = 32;
/// The longest part of a name that is kept, in bytes.
const PART: usize = 200;
/// What a tar may read for the headers in front of one entry: long names and the like.
const TAR_HEADERS: u64 = 1 << 20;
const NAMES: usize = 20;
const CHUNK: usize = 64 * 1024;
/// How often the progress of one large file is said.
const SAY_EVERY: u64 = 16 << 20;
/// Makes git pass over a folder.
const HIDE: &str = ".gitignore";
pub const SUMMARY: &str = "SUMMARY.md";
pub const BUNDLES: &str = "bundles";
pub const ATTACHMENTS: &str = "attachments";

/// What an unpacked bundle may be at most.
#[derive(Debug, Clone)]
pub struct Limits {
    /// Bytes of one file.
    pub file: u64,
    /// Bytes of the bundle.
    pub total: u64,
    pub entries: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            file: 1 << 30,
            total: 2 << 30,
            entries: 20_000,
        }
    }
}

pub struct Control<'a> {
    pub cancel: &'a AtomicBool,
    /// Told the bundle as it grows.
    pub report: &'a (dyn Fn(&Bundle) + Sync),
}

/// An archive that was checked, and the folder that waits for it.
pub struct Reserved {
    archive: File,
    len: u64,
    /// The name of the archive's file.
    file_name: String,
    name: String,
    /// `.switchyard` of the agent's folder.
    state: Dir,
    /// `.switchyard/bundles`, and the bundle's own folder, held open: all is done through them.
    bundles: Dir,
    root: Dir,
}

impl Reserved {
    pub fn bundle(&self, id: &str) -> Bundle {
        Bundle {
            id: id.into(),
            name: self.name.clone(),
            path: format!(".switchyard/{BUNDLES}/{}", self.name),
            state: BundleState::Unpacking,
            reason: None,
            done: None,
            total: None,
            files: 0,
            bytes: 0,
            from: None,
            to: None,
            folders: Vec::new(),
            errors: Vec::new(),
            largest: Vec::new(),
            left_out: Vec::new(),
            stopped: None,
            counted: None,
            notes: Vec::new(),
        }
    }
}

fn text(e: WorkspaceError) -> String {
    match e {
        WorkspaceError::Io(e) => io_text(&e),
        e => e.to_string(),
    }
}

fn io_text(e: &io::Error) -> String {
    match e.raw_os_error() {
        Some(libc::ENOSPC) | Some(libc::EDQUOT) => "the disk is full".into(),
        _ => e.to_string(),
    }
}

/// The folder `name` in `parent`, made when it is not there.
fn made(parent: &Dir, name: &str) -> Result<Dir, String> {
    match parent.mkdir(name) {
        Ok(()) | Err(WorkspaceError::DestinationExists(_)) => {}
        Err(e) => return Err(text(e)),
    }
    parent
        .subdir(name)
        .map_err(|_| format!("{name} in the agent's folder is a link or not a folder"))
}

fn hidden(dir: &Dir) -> Result<(), String> {
    match dir.create_private(HIDE) {
        Ok(mut file) => file.write_all(b"*\n").map_err(|e| io_text(&e)),
        Err(WorkspaceError::DestinationExists(_)) => Ok(()),
        Err(e) => Err(text(e)),
    }
}

// The field widths of statvfs differ between systems.
#[allow(clippy::unnecessary_cast, clippy::useless_conversion)]
fn free_bytes(path: &Path) -> Option<u64> {
    let path = CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(path.as_ptr(), &mut st) } != 0 {
        return None;
    }
    Some(u64::from(st.f_bavail).saturating_mul(st.f_frsize as u64))
}

pub(crate) fn thousands(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

pub(crate) fn size(bytes: u64) -> String {
    const UNITS: [(u64, &str); 3] = [(1 << 30, "GB"), (1 << 20, "MB"), (1 << 10, "KB")];
    for (unit, name) in UNITS {
        if bytes >= unit {
            let value = format!("{:.1}", bytes as f64 / unit as f64);
            return format!("{} {name}", value.trim_end_matches(".0"));
        }
    }
    format!("{bytes} bytes")
}

/// A name as a disk may compare it: without case, and in one Unicode form. Upper case first:
/// a long s is an s to a disk that folds case.
fn folded(name: &str) -> String {
    name.nfc()
        .flat_map(char::to_uppercase)
        .flat_map(char::to_lowercase)
        .nfc()
        .collect()
}

fn cut(text: &str, bytes: usize) -> &str {
    let mut end = text.len().min(bytes);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

pub(crate) fn plain(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            c if c.is_control() => '_',
            '\u{2028}' | '\u{2029}' => '_',
            c => c,
        })
        .collect()
}

/// "name-2.ext" for the second, and never longer than a part may be.
fn numbered(name: &str, number: u32) -> String {
    let (stem, extension) = match name.rfind('.') {
        Some(at) if at > 0 && name.len() - at < 20 => name.split_at(at),
        _ => (name, ""),
    };
    let suffix = match number {
        1 => String::new(),
        n => format!("-{n}"),
    };
    let stem = cut(stem, PART - extension.len() - suffix.len());
    format!("{stem}{suffix}{extension}")
}

/// The parts of an entry's name. Empty for the root of the archive itself.
fn parts(name: &str) -> Result<Vec<String>, LeftOutReason> {
    let mut name = name;
    // `tar -C folder .` writes every name with this in front.
    while let Some(rest) = name.strip_prefix("./") {
        name = rest;
    }
    let name = name.strip_suffix(['/', '\\']).unwrap_or(name);
    if name.is_empty() || name == "." {
        return Ok(Vec::new());
    }
    let parts: Vec<&str> = name.split(['/', '\\']).collect();
    let drive = matches!(parts[0].as_bytes(), [letter, b':'] if letter.is_ascii_alphabetic());
    if drive || parts.iter().any(|p| matches!(*p, "" | "." | "..")) {
        return Err(LeftOutReason::LeavesFolder);
    }
    if parts.len() > DEPTH {
        return Err(LeftOutReason::TooDeep);
    }
    Ok(parts
        .into_iter()
        .map(|part| {
            let part = plain(part);
            // Git would run what a repository of the archive configures.
            match folded(&part) == ".git" {
                true => ".git_".into(),
                false => cut(&part, PART).to_string(),
            }
        })
        .collect())
}

/// Why the unpacking ends before the archive does.
#[derive(Debug)]
enum Stop {
    Cancelled,
    /// "one file" or the bundle reached this.
    Limit(String),
    Damaged,
    /// The archive cannot be unpacked at all, with the reason.
    AsIs(String),
    Failed(String),
}

/// Why one entry did not become a file.
enum Wrote {
    Stop(Stop),
    /// Its bytes could not be read.
    Unreadable,
}

impl From<Stop> for Wrote {
    fn from(stop: Stop) -> Self {
        Wrote::Stop(stop)
    }
}

/// What a folder holds that matters to git.
#[derive(Default)]
struct Seen {
    heads: Vec<usize>,
    objects: bool,
    refs: bool,
    commondir: bool,
}

/// A file that was written, by its parts below the bundle's folder.
pub(crate) struct Written {
    pub parts: Vec<String>,
    pub bytes: u64,
}

impl Written {
    pub(crate) fn path(&self) -> String {
        self.parts.join("/")
    }
}

struct Sink<'a> {
    root: Dir,
    limits: Limits,
    control: &'a Control<'a>,
    bundle: Bundle,
    /// The chosen name of each folder of the archive.
    folders: HashMap<(String, String), String>,
    taken: HashSet<(String, String)>,
    /// By folder and the name a second one would get: the number the last one got.
    numbers: HashMap<(String, String), u32>,
    files: Vec<Written>,
    /// By folder.
    seen: HashMap<String, Seen>,
    /// The `HEAD` files that were renamed.
    renamed: u64,
    /// Bytes written, also of files that were removed again.
    written: u64,
    said_at: u64,
    entries: u64,
    /// The entries that were read to their end.
    whole: u64,
    /// What the summary says beside the figures.
    notes: Vec<String>,
}

impl Sink<'_> {
    fn check(&self) -> Result<(), Stop> {
        match self.control.cancel.load(Ordering::SeqCst) {
            true => Err(Stop::Cancelled),
            false => Ok(()),
        }
    }

    fn say(&mut self) {
        self.said_at = self.written;
        (self.control.report)(&self.bundle);
    }

    fn left_out(&mut self, reason: LeftOutReason, name: &str, count: u64) {
        let count = u32::try_from(count).unwrap_or(u32::MAX);
        let all = &mut self.bundle.left_out;
        let at = match all.iter().position(|l| l.reason == reason) {
            Some(at) => at,
            None => {
                all.push(LeftOut {
                    reason,
                    count: 0,
                    names: Vec::new(),
                });
                all.len() - 1
            }
        };
        all[at].count = all[at].count.saturating_add(count);
        if all[at].names.len() < NAMES && !name.is_empty() {
            let name = plain(name).chars().take(PART).collect();
            all[at].names.push(name);
        }
    }

    /// Takes the next entry into account.
    fn entry(&mut self) -> Result<(), Stop> {
        self.check()?;
        if self.entries >= self.limits.entries {
            let what = format!("{} entries", thousands(self.limits.entries));
            return Err(Stop::Limit(what));
        }
        self.entries += 1;
        self.bundle.done = Some(u32::try_from(self.entries).unwrap_or(u32::MAX));
        Ok(())
    }

    /// Makes "name", or the next of "name-2" and so on that is free in the folder `parent`.
    fn make_free<T>(
        &mut self,
        parent: &str,
        name: &str,
        mut make: impl FnMut(&str) -> crate::Result<T>,
    ) -> crate::Result<(String, T)> {
        // Names that are cut for their number share one count: cut as for the longest number.
        let family = (parent.to_string(), folded(&numbered(name, u32::MAX)));
        let mut number = 1;
        loop {
            let candidate = numbered(name, number);
            let key = (parent.to_string(), folded(&candidate));
            if !self.taken.contains(&key) {
                match make(&candidate) {
                    Ok(made) => {
                        self.taken.insert(key);
                        if number > 1 {
                            self.numbers.insert(family, number);
                        }
                        return Ok((candidate, made));
                    }
                    // The disk takes it for another one.
                    Err(WorkspaceError::DestinationExists(_)) => {}
                    Err(e) => return Err(e),
                }
            }
            number = match number {
                1 => self.numbers.get(&family).map_or(2, |last| last + 1),
                n => n + 1,
            };
        }
    }

    /// The folder for these parts, made as needed, and its chosen names.
    fn folder(&mut self, parts: &[String]) -> Result<(Dir, Vec<String>), Stop> {
        let failed = |e| Stop::Failed(text(e));
        let mut dir = self.root.try_clone();
        let mut chosen: Vec<String> = Vec::new();
        for part in parts {
            let parent = chosen.join("/");
            let key = (parent.clone(), part.clone());
            let name = match self.folders.get(&key) {
                Some(name) => name.clone(),
                None => {
                    let here = dir.map_err(failed)?;
                    let (name, ()) = self
                        .make_free(&parent, part, |name| here.mkdir(name))
                        .map_err(failed)?;
                    self.folders.insert(key, name.clone());
                    self.look(&parent, &name, None)?;
                    dir = Ok(here);
                    name
                }
            };
            dir = dir.and_then(|d| d.subdir(&name));
            chosen.push(name);
        }
        Ok((dir.map_err(failed)?, chosen))
    }

    fn reopen(&self, parts: &[String]) -> crate::Result<Dir> {
        let mut dir = self.root.try_clone()?;
        for part in parts {
            dir = dir.subdir(part)?;
        }
        Ok(dir)
    }

    /// Writes a file from what `from` gives, counting what is written.
    fn write(&mut self, parts: &[String], from: &mut dyn Read) -> Result<usize, Wrote> {
        let Some((last, above)) = parts.split_last() else {
            return Err(Wrote::Unreadable);
        };
        let (dir, chosen) = self.folder(above)?;
        self.write_into(dir, chosen, last, from)
    }

    /// Writes a file into a folder of the bundle, whose chosen names are `chosen`.
    fn write_into(
        &mut self,
        dir: Dir,
        mut chosen: Vec<String>,
        last: &str,
        from: &mut dyn Read,
    ) -> Result<usize, Wrote> {
        let parent = chosen.join("/");
        let (name, mut file) = self
            .make_free(&parent, last, |name| dir.create_private(name))
            .map_err(|e| Stop::Failed(text(e)))?;
        chosen.push(name.clone());
        let at = self.files.len();
        self.files.push(Written {
            parts: chosen,
            bytes: 0,
        });
        self.bundle.files += 1;
        // Before its bytes are there. The open file follows a new name.
        self.look(&parent, &name, Some(at))?;
        let mut buffer = vec![0; CHUNK];
        loop {
            self.check()?;
            let n = match from.read(&mut buffer) {
                Ok(0) => return Ok(at),
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => return Err(Wrote::Unreadable),
            };
            let of_file = self.limits.file.saturating_sub(self.files[at].bytes);
            let of_bundle = self.limits.total.saturating_sub(self.written);
            let fits = (n as u64).min(of_file).min(of_bundle);
            file.write_all(&buffer[..fits as usize])
                .map_err(|e| Stop::Failed(io_text(&e)))?;
            self.files[at].bytes += fits;
            self.written += fits;
            self.bundle.bytes += fits;
            if fits < n as u64 {
                let what = match of_file < of_bundle {
                    true => format!("{} for one file", size(self.limits.file)),
                    false => size(self.limits.total),
                };
                return Err(Stop::Limit(what).into());
            }
            if self.written - self.said_at >= SAY_EVERY {
                self.say();
            }
        }
    }

    /// Takes back a file whose bytes turned out to be wrong.
    fn unwrite(&mut self) {
        let Some(file) = self.files.pop() else {
            return;
        };
        if let Some((name, above)) = file.parts.split_last() {
            if let Ok(dir) = self.reopen(above) {
                let _ = dir.unlink(name);
            }
        }
        self.bundle.files -= 1;
        self.bundle.bytes -= file.bytes;
    }

    /// Git takes a folder with `HEAD` beside `objects` and `refs`, or beside `commondir`, for a
    /// repository, and runs what its `config` says. The order in an archive is free, so each new
    /// name is looked at as it is made, and a `HEAD` that is in such company is renamed at once.
    /// Names are compared as a disk that folds case would. `file` is the place of a new file.
    fn look(&mut self, parent: &str, name: &str, file: Option<usize>) -> Result<(), Stop> {
        let name = folded(name);
        let seen = self.seen.entry(parent.to_string()).or_default();
        match name.as_str() {
            "head" => seen.heads.extend(file),
            "objects" => seen.objects = true,
            "refs" => seen.refs = true,
            "commondir" => seen.commondir = true,
            _ => return Ok(()),
        }
        if !(seen.commondir || (seen.objects && seen.refs)) {
            return Ok(());
        }
        for at in std::mem::take(&mut seen.heads) {
            // One that was taken back leaves its place to the next file.
            let Some((name, above)) = self.files.get(at).and_then(|f| f.parts.split_last()) else {
                continue;
            };
            if folded(name) != "head" || above.join("/") != parent {
                continue;
            }
            let (name, above) = (name.clone(), above.to_vec());
            let dir = self.reopen(&above).map_err(|e| Stop::Failed(text(e)))?;
            let (new, ()) = self
                .make_free(parent, &format!("{name}_"), |new| dir.move_new(&name, new))
                .map_err(|e| Stop::Failed(text(e)))?;
            if let Some(last) = self.files[at].parts.last_mut() {
                *last = new;
            }
            self.renamed += 1;
        }
        Ok(())
    }

    /// One `.gz` inside is unpacked beside it; an archive inside stays as it is.
    fn inner(&mut self, at: usize) -> Result<(), Stop> {
        let file = &self.files[at];
        let (path, parts) = (file.path(), file.parts.clone());
        let name = parts.last().cloned().unwrap_or_default();
        let lower = name.to_lowercase();
        const ARCHIVES: [&str; 9] = [
            ".zip", ".tar", ".tgz", ".tar.gz", ".7z", ".rar", ".xz", ".zst", ".bz2",
        ];
        if ARCHIVES.iter().any(|end| lower.ends_with(end)) {
            self.left_out(LeftOutReason::ArchiveInside, &path, 1);
            return Ok(());
        }
        if !lower.ends_with(".gz") || name.len() == 3 {
            return Ok(());
        }
        // By the rule of every name: what is left may be `.git`, or `..`.
        let (above, short) = (&parts[..parts.len() - 1], &name[..name.len() - 3]);
        let name = match self::parts(short).as_deref() {
            Ok([name]) => name.clone(),
            _ => {
                self.left_out(LeftOutReason::LeavesFolder, &path, 1);
                return Ok(());
            }
        };
        let packed = self
            .reopen(above)
            .and_then(|d| d.open_regular_for_read(&parts[parts.len() - 1], u64::MAX))
            .map_err(|e| Stop::Failed(text(e)))?;
        let Some(packed) = packed else {
            return Ok(());
        };
        // Beside it: the folder it is in has its chosen name already.
        let dir = self.reopen(above).map_err(|e| Stop::Failed(text(e)))?;
        match self.write_into(dir, above.to_vec(), &name, &mut MultiGzDecoder::new(packed)) {
            Ok(_) => Ok(()),
            Err(Wrote::Stop(stop)) => Err(stop),
            Err(Wrote::Unreadable) => {
                self.unwrite();
                self.left_out(LeftOutReason::Unreadable, &path, 1);
                Ok(())
            }
        }
    }
}

enum Format {
    Zip,
    Tar,
    TarGz,
    Gz,
    Plain,
}

fn head_of(from: &mut dyn Read) -> (Vec<u8>, bool) {
    let mut head = Vec::new();
    let read = from.take(512).read_to_end(&mut head).is_ok();
    (head, read)
}

/// A first block of a tar: its checksum is right.
fn is_tar(head: &[u8]) -> bool {
    if head.len() < 512 {
        return false;
    }
    let written = std::str::from_utf8(&head[148..156])
        .ok()
        .map(|t| t.trim_matches(['\0', ' ']))
        .and_then(|t| u32::from_str_radix(t, 8).ok());
    let sum: u32 = head[..512]
        .iter()
        .enumerate()
        .map(|(i, &b)| match i {
            148..=155 => u32::from(b' '),
            _ => u32::from(b),
        })
        .sum();
    written == Some(sum)
}

fn format_of(archive: &File, len: u64, name: &str) -> Result<Format, Stop> {
    let lower = name.to_lowercase();
    let ends = |e: &str| lower.ends_with(e);
    let (head, _) = head_of(&mut Span::new(archive, 0, len));
    let not_unpacked = |format: &str| {
        Err(Stop::AsIs(format!(
            "Switchyard cannot unpack a {format} archive: the agent got the file as it is."
        )))
    };
    let damaged = || {
        Err(Stop::AsIs(
            "The archive is damaged from the start: the agent got the file as it is.".into(),
        ))
    };
    for (magic, format, extension) in [
        (&b"7z\xbc\xaf\x27\x1c"[..], ".7z", ".7z"),
        (b"\xfd7zXZ\0", ".xz", ".xz"),
        (b"\x28\xb5\x2f\xfd", ".zst", ".zst"),
        (b"BZh", ".bz2", ".bz2"),
        (b"Rar!\x1a\x07", ".rar", ".rar"),
    ] {
        if head.starts_with(magic) || ends(extension) {
            return not_unpacked(format);
        }
    }
    if head.starts_with(b"PK\x03\x04") || head.starts_with(b"PK\x05\x06") {
        return Ok(Format::Zip);
    }
    if head.starts_with(b"\x1f\x8b") {
        let mut gz = MultiGzDecoder::new(Span::new(archive, 0, len));
        let (head, read) = head_of(&mut gz);
        return match () {
            _ if is_tar(&head) => Ok(Format::TarGz),
            _ if !read && head.is_empty() => damaged(),
            _ => Ok(Format::Gz),
        };
    }
    if is_tar(&head) {
        return Ok(Format::Tar);
    }
    if ends(".zip") {
        // A program that unpacks itself has other bytes in front.
        return Ok(Format::Zip);
    }
    if ends(".tar") || ends(".tgz") || ends(".gz") {
        return damaged();
    }
    Ok(Format::Plain)
}

fn unpack_zip(sink: &mut Sink, archive: &File, len: u64) -> Result<(), Stop> {
    let Some(list) = zip::open(archive, len) else {
        return Err(Stop::AsIs(
            "The archive is damaged from the start: the agent got the file as it is.".into(),
        ));
    };
    // What the whole list says, before anything is written.
    let (mut total, mut readable, mut unknown) = (0u64, false, false);
    for entry in list.entries(archive) {
        sink.check()?;
        let Ok(entry) = entry else {
            break;
        };
        if entry.encrypted {
            return Err(Stop::AsIs(
                "The zip is protected by a password: the agent got the file as it is.".into(),
            ));
        }
        total += 1;
        match entry.method {
            zip::STORED | zip::DEFLATED => readable = true,
            _ => unknown = true,
        }
    }
    if unknown && !readable {
        return Err(Stop::AsIs(
            "The zip uses a compression that Switchyard cannot read: the agent got the file as it \
             is."
            .into(),
        ));
    }
    sink.bundle.total = Some(u32::try_from(total.min(sink.limits.entries)).unwrap_or(u32::MAX));
    for (at, entry) in list.entries(archive).enumerate() {
        let entry = entry.map_err(|_| Stop::Damaged)?;
        let remaining = total - at as u64;
        let done = one_zip_entry(sink, archive, &list, &entry);
        if let Err(Stop::Limit(what)) = done {
            sink.left_out(LeftOutReason::OverLimit, &entry.name, remaining);
            return Err(Stop::Limit(format!(
                "{what}: {} entries were not unpacked",
                thousands(remaining)
            )));
        }
        done?;
        sink.whole += 1;
        sink.say();
    }
    // The list ended before the file says it does.
    let listed = list.entries(archive).any(|e| e.is_err());
    match listed {
        true => Err(Stop::Damaged),
        false => Ok(()),
    }
}

fn one_zip_entry(
    sink: &mut Sink,
    archive: &File,
    list: &zip::Zip,
    entry: &zip::Entry,
) -> Result<(), Stop> {
    sink.entry()?;
    let parts = match parts(&entry.name) {
        Ok(parts) => parts,
        Err(reason) => {
            sink.left_out(reason, &entry.name, 1);
            return Ok(());
        }
    };
    // The bits as the ZIP format stores them, the same on every system.
    const KIND: u32 = 0o170_000;
    const LINK: u32 = 0o120_000;
    const FILE: u32 = 0o100_000;
    const FOLDER: u32 = 0o040_000;
    let kind = entry.mode & KIND;
    if kind == LINK {
        sink.left_out(LeftOutReason::Link, &entry.name, 1);
        return Ok(());
    }
    if kind != 0 && kind != FILE && kind != FOLDER {
        sink.left_out(LeftOutReason::NotAFile, &entry.name, 1);
        return Ok(());
    }
    if kind == FOLDER || entry.name.ends_with(['/', '\\']) || parts.is_empty() {
        sink.folder(&parts)?;
        return Ok(());
    }
    let data = list
        .data(archive, entry)
        .filter(|_| matches!(entry.method, zip::STORED | zip::DEFLATED));
    let Some(data) = data else {
        sink.left_out(LeftOutReason::Unreadable, &entry.name, 1);
        return Ok(());
    };
    let mut from: Box<dyn Read + '_> = match entry.method {
        zip::STORED => Box::new(data),
        _ => Box::new(DeflateDecoder::new(data)),
    };
    let mut from = Checked {
        from: &mut from,
        crc: flate2::Crc::new(),
        expected: entry.crc,
    };
    let before = sink.files.len();
    match sink.write(&parts, &mut from) {
        Ok(at) => sink.inner(at),
        Err(Wrote::Stop(stop)) => Err(stop),
        Err(Wrote::Unreadable) => {
            if sink.files.len() > before {
                sink.unwrite();
            }
            sink.left_out(LeftOutReason::Unreadable, &entry.name, 1);
            Ok(())
        }
    }
}

/// Fails at the end when the bytes are not the ones that were stored.
struct Checked<'a> {
    from: &'a mut dyn Read,
    crc: flate2::Crc,
    expected: u32,
}

impl Read for Checked<'_> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let n = self.from.read(out)?;
        self.crc.update(&out[..n]);
        if n == 0 && !out.is_empty() && self.crc.sum() != self.expected {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(n)
    }
}

/// What a tar is read through: the reader of the crate takes a long name or an extension header
/// whole, so it may only read so much before the next entry.
struct Budget<'a, R> {
    from: R,
    left: Rc<Cell<u64>>,
    cancel: &'a AtomicBool,
}

impl<R: Read> Read for Budget<'_, R> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if self.cancel.load(Ordering::SeqCst) {
            return Err(io::Error::other("cancelled"));
        }
        let left = self.left.get();
        if left == 0 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let most = left.min(out.len() as u64) as usize;
        let n = self.from.read(&mut out[..most])?;
        self.left.set(left - n as u64);
        Ok(n)
    }
}

/// What follows the end of a tar.
enum Behind {
    Nothing,
    /// The first block of another one.
    Tar(Vec<u8>),
    Other,
}

fn behind(sink: &Sink, from: &mut impl Read) -> Result<Behind, Stop> {
    let mut zeros = 0u64;
    loop {
        sink.check()?;
        let mut block = Vec::new();
        // What cannot be read behind the end is no part of the archive.
        let read = from.by_ref().take(512).read_to_end(&mut block).is_ok();
        if !read || block.is_empty() {
            return Ok(Behind::Nothing);
        }
        if block.iter().any(|&b| b != 0) {
            return Ok(match is_tar(&block) {
                true => Behind::Tar(block),
                false => Behind::Other,
            });
        }
        zeros += block.len() as u64;
        if zeros > sink.limits.total {
            return Ok(Behind::Nothing);
        }
    }
}

/// Whether PAX stores this file in its sparse form, which is a map and the parts, and its name.
fn sparse_name<R: Read>(entry: &mut tar::Entry<R>) -> Option<Option<String>> {
    let mut sparse = false;
    let mut name = None;
    for extension in entry.pax_extensions().ok()??.flatten() {
        if extension.key_bytes().starts_with(b"GNU.sparse.") {
            sparse = true;
            if extension.key_bytes() == b"GNU.sparse.name" {
                name = Some(String::from_utf8_lossy(extension.value_bytes()).into_owned());
            }
        }
    }
    sparse.then_some(name)
}

fn unpack_tar(sink: &mut Sink, mut from: impl Read) -> Result<(), Stop> {
    // Data of entries that were not wanted is decompressed too, so it counts.
    let (mut declared, mut sparse) = (0u64, 0u64);
    let mut head = Vec::new();
    let done = loop {
        let chained = io::Cursor::new(head).chain(&mut from);
        if let Err(stop) = unpack_one_tar(sink, chained, &mut declared, &mut sparse) {
            break Err(stop);
        }
        match behind(sink, &mut from) {
            Ok(Behind::Tar(block)) => head = block,
            Ok(Behind::Nothing) => break Ok(()),
            Ok(Behind::Other) => {
                sink.notes.push(
                    "There is more behind the end of the archive that is no tar: it was not \
                     read."
                        .into(),
                );
                break Ok(());
            }
            Err(stop) => break Err(stop),
        }
    };
    if sparse > 0 {
        sink.notes.push(format!(
            "{} sparse files were left out: Switchyard does not expand the sparse form of PAX.",
            thousands(sparse)
        ));
    }
    done
}

fn unpack_one_tar(
    sink: &mut Sink,
    from: impl Read,
    declared: &mut u64,
    sparse: &mut u64,
) -> Result<(), Stop> {
    let budget = Rc::new(Cell::new(TAR_HEADERS));
    let cancel = sink.control.cancel;
    let mut archive = tar::Archive::new(Budget {
        from,
        left: budget.clone(),
        cancel,
    });
    let mut entries = archive.entries().map_err(|_| Stop::Damaged)?;
    loop {
        let entry = entries.next();
        sink.check()?;
        let Some(entry) = entry else {
            return Ok(());
        };
        let mut entry = entry.map_err(|_| Stop::Damaged)?;
        let kind = entry.header().entry_type();
        let physical = match kind.is_gnu_sparse() {
            true => entry.header().entry_size().map_err(|_| Stop::Damaged)?,
            false => entry.size(),
        };
        if kind.is_pax_global_extensions() {
            budget.set(physical.saturating_add(TAR_HEADERS));
            continue;
        }
        let pax_sparse = sparse_name(&mut entry);
        let name = match &pax_sparse {
            Some(Some(name)) => name.clone(),
            _ => String::from_utf8_lossy(&entry.path_bytes()).into_owned(),
        };
        let over = |sink: &mut Sink, what: String| {
            sink.left_out(LeftOutReason::OverLimit, &name, 1);
            Stop::Limit(format!("{what}: the rest was not unpacked"))
        };
        match sink.entry() {
            Err(Stop::Limit(what)) => return Err(over(sink, what)),
            other => other?,
        }
        let file = kind.is_file() || kind.is_contiguous() || kind.is_gnu_sparse();
        let folder = kind.is_dir() || (file && name.ends_with(['/', '\\']));
        let mut skipped = true;
        match parts(&name) {
            Err(reason) => sink.left_out(reason, &name, 1),
            Ok(_) if kind.is_symlink() || kind.is_hard_link() => {
                sink.left_out(LeftOutReason::Link, &name, 1)
            }
            Ok(parts) if folder => drop(sink.folder(&parts)?),
            Ok(_) if !file => sink.left_out(LeftOutReason::NotAFile, &name, 1),
            // Its bytes are not the file's.
            Ok(_) if pax_sparse.is_some() => {
                *sparse += 1;
                sink.left_out(LeftOutReason::Unreadable, &name, 1)
            }
            Ok(parts) => {
                skipped = false;
                let whole = entry.size();
                // The limits of the writing hold for the data.
                budget.set(u64::MAX);
                match sink.write(&parts, &mut entry) {
                    Ok(at) if sink.files[at].bytes < whole => return Err(Stop::Damaged),
                    Ok(at) => match sink.inner(at) {
                        Err(Stop::Limit(what)) => return Err(over(sink, what)),
                        other => other?,
                    },
                    Err(Wrote::Stop(Stop::Limit(what))) => return Err(over(sink, what)),
                    Err(Wrote::Stop(stop)) => return Err(stop),
                    Err(Wrote::Unreadable) => return Err(Stop::Damaged),
                }
            }
        }
        if skipped {
            *declared = declared.saturating_add(physical);
            if *declared > sink.limits.total {
                return Err(over(sink, size(sink.limits.total)));
            }
        }
        budget.set(physical.saturating_add(TAR_HEADERS));
        sink.whole += 1;
        sink.say();
    }
}

/// A `.gz` or a plain file that is the whole bundle.
fn unpack_one(sink: &mut Sink, name: &str, from: &mut dyn Read) -> Result<(), Stop> {
    sink.entry()?;
    let parts = parts(name).unwrap_or_default();
    let parts = match parts.is_empty() {
        true => vec!["file".to_string()],
        false => parts,
    };
    match sink.write(&parts, from) {
        Ok(at) => sink.inner(at),
        Err(Wrote::Stop(Stop::Limit(what))) => {
            sink.left_out(LeftOutReason::OverLimit, name, 1);
            Err(Stop::Limit(format!("{what}: the rest was not unpacked")))
        }
        Err(Wrote::Stop(stop)) => Err(stop),
        Err(Wrote::Unreadable) => Err(Stop::Damaged),
    }
}

fn unpack(sink: &mut Sink, archive: &File, len: u64, name: &str) -> Result<(), Stop> {
    let whole = Span::new(archive, 0, len);
    match format_of(archive, len, name)? {
        Format::Zip => unpack_zip(sink, archive, len),
        Format::Tar => unpack_tar(sink, whole),
        Format::TarGz => unpack_tar(sink, MultiGzDecoder::new(whole)),
        Format::Gz => {
            let inside = match name.to_lowercase().ends_with(".gz") {
                true => &name[..name.len() - 3],
                false => name,
            };
            unpack_one(sink, inside, &mut MultiGzDecoder::new(whole))
        }
        Format::Plain => unpack_one(sink, name, &mut { whole }),
    }
}

/// The archive's name without what says that it is one.
fn folder_name(file_name: &str) -> String {
    let lower = file_name.to_lowercase();
    let end = [".tar.gz", ".tgz", ".tar", ".zip", ".gz"]
        .iter()
        .find(|end| lower.ends_with(*end))
        .map_or(0, |end| end.len());
    let stem = plain(&file_name[..file_name.len() - end]).replace(['/', '\\'], "_");
    let stem = cut(stem.trim(), 100);
    match stem {
        "" => "bundle".into(),
        s if s.starts_with('.') => format!("_{s}"),
        s => s.into(),
    }
}

/// The first of "name", "name-2" and so on that `make` can make.
fn first_free<T>(
    name: &str,
    there: &Dir,
    mut make: impl FnMut(&str) -> crate::Result<T>,
) -> Result<(String, T), String> {
    let taken: HashSet<String> = there
        .names()
        .map_err(text)?
        .iter()
        .map(|name| folded(&name.to_string_lossy()))
        .collect();
    let mut number = 0;
    loop {
        number += 1;
        let candidate = numbered(name, number);
        if taken.contains(&folded(&candidate)) {
            continue;
        }
        match make(&candidate) {
            Ok(made) => return Ok((candidate, made)),
            Err(WorkspaceError::DestinationExists(_)) => continue,
            Err(e) => return Err(text(e)),
        }
    }
}

/// Checks the archive and the disk and makes the folder of the bundle. The error is the reason,
/// for the owner.
pub fn reserve(folder: &str, source: &Path, name: &str) -> Result<Reserved, String> {
    if !source.is_absolute() {
        return Err("not a full path".into());
    }
    // A pipe would hold the open until somebody writes to it.
    let is_file = std::fs::metadata(source)
        .map_err(|_| "there is no such file".to_string())?
        .is_file();
    if !is_file {
        return Err("not a file".into());
    }
    let archive = File::open(source).map_err(|e| io_text(&e))?;
    let len = archive.metadata().map_err(|e| io_text(&e))?.len();
    if len > ARCHIVE_BYTES {
        return Err(format!("larger than {}", size(ARCHIVE_BYTES)));
    }
    let folder = std::fs::canonicalize(folder).map_err(|_| "the agent's folder is gone")?;
    if let Some(free) = free_bytes(&folder) {
        if free < len + SPARE_DISK {
            return Err(format!(
                "not enough disk: {} free, {} needed",
                size(free),
                size(len + SPARE_DISK)
            ));
        }
    }
    let state = made(&Dir::open(&folder).map_err(text)?, ".switchyard")?;
    let bundles = made(&state, BUNDLES)?;
    hidden(&bundles)?;
    let file_name = plain(name);
    let (name, ()) = first_free(&folder_name(&file_name), &bundles, |n| bundles.mkdir(n))?;
    let root = bundles.subdir(&name).map_err(text)?;
    Ok(Reserved {
        archive,
        len,
        file_name,
        name,
        state,
        bundles,
        root,
    })
}

/// Copies the archive as it is into the agent's attachments.
fn give_as_is(
    reserved: &Reserved,
    mut bundle: Bundle,
    reason: String,
    control: &Control,
) -> Result<Bundle, Stop> {
    let failed = Stop::Failed;
    let dir = made(&reserved.state, ATTACHMENTS).map_err(failed)?;
    hidden(&dir).map_err(failed)?;
    let (name, mut to) =
        first_free(&reserved.file_name, &dir, |n| dir.create_private(n)).map_err(failed)?;
    let mut from = Span::new(&reserved.archive, 0, reserved.len);
    let mut buffer = vec![0; CHUNK];
    let copied = loop {
        if control.cancel.load(Ordering::SeqCst) {
            break Err(Stop::Cancelled);
        }
        match from.read(&mut buffer) {
            Ok(0) => break Ok(()),
            Ok(n) => {
                if let Err(e) = to.write_all(&buffer[..n]) {
                    break Err(Stop::Failed(io_text(&e)));
                }
                bundle.bytes += n as u64;
            }
            Err(e) => break Err(Stop::Failed(io_text(&e))),
        }
    };
    if let Err(stop) = copied {
        let _ = dir.unlink(&name);
        return Err(stop);
    }
    bundle.path = format!(".switchyard/{ATTACHMENTS}/{name}");
    bundle.name = name;
    bundle.state = BundleState::GivenAsIs;
    bundle.reason = Some(reason);
    bundle.files = 1;
    Ok(bundle)
}

fn finished(mut bundle: Bundle, state: BundleState, reason: Option<String>) -> Bundle {
    bundle.state = state;
    bundle.reason = reason;
    bundle.files = 0;
    bundle.bytes = 0;
    bundle.left_out.clear();
    bundle
}

/// Removes a bundle from the agent's folder; `path` is relative to it, as `Bundle.path` says.
pub fn remove(folder: &str, path: &str) -> Result<(), String> {
    let inside = path.strip_prefix(".switchyard/");
    let (kind, name) = inside
        .and_then(|p| p.split_once('/'))
        .ok_or("not a bundle")?;
    let ours = matches!(kind, BUNDLES | ATTACHMENTS);
    if !ours || matches!(name, "" | "." | ".." | HIDE) || name.contains('/') {
        return Err("not a bundle".into());
    }
    let Ok(canonical) = std::fs::canonicalize(folder) else {
        return Ok(());
    };
    let state = Dir::open(&canonical).and_then(|d| d.subdir(".switchyard"));
    let Ok(dir) = state.and_then(|s| s.subdir(kind)) else {
        return Ok(());
    };
    match dir.subdir(name) {
        Ok(bundle) if kind == BUNDLES => {
            bundle.remove_contents().map_err(text)?;
            dir.rmdir(name).map_err(text)?;
        }
        // A file, or a link that stands where the folder was.
        _ => match dir.unlink(name) {
            Err(WorkspaceError::Io(e)) if e.kind() == io::ErrorKind::NotFound => {}
            other => other.map_err(text)?,
        },
    }
    tidy(folder);
    Ok(())
}

/// Removes the folders of bundles that hold nothing any more, so that nothing of Switchyard's is
/// left behind in a folder of the owner.
pub fn tidy(folder: &str) {
    let opened = std::fs::canonicalize(folder)
        .ok()
        .and_then(|f| Dir::open(&f).ok());
    let Some(folder) = opened else {
        return;
    };
    let Ok(state) = folder.subdir(".switchyard") else {
        return;
    };
    for kind in [BUNDLES, ATTACHMENTS] {
        let Ok(dir) = state.subdir(kind) else {
            continue;
        };
        if dir
            .names()
            .is_ok_and(|names| names.iter().all(|n| n == HIDE))
        {
            let _ = dir.unlink(HIDE);
            // Only when empty.
            let _ = state.rmdir(kind);
        }
    }
    let _ = folder.rmdir(".switchyard");
}

fn marker(id: &str) -> String {
    format!(".unfinished-{id}")
}

impl Reserved {
    /// Notes which folder belongs to an unpacking that has not ended, so that one that is cut
    /// off can be taken away later. [`run`] removes the note.
    pub fn mark(&self, id: &str) -> Result<(), String> {
        let mut note = self.bundles.create_private(&marker(id)).map_err(text)?;
        note.write_all(self.name.as_bytes())
            .map_err(|e| io_text(&e))
    }
}

/// The folder's name in the note of an unfinished unpacking.
fn noted(bundles: &Dir, note: &str) -> Option<String> {
    let mut file = bundles.open_regular_for_read(note, 4096).ok()??;
    let mut name = String::new();
    file.read_to_string(&mut name).ok()?;
    Some(name)
}

/// Removes what an unpacking left that never ended.
pub fn remove_unfinished(folder: &str, id: &str) -> Result<(), String> {
    let opened = std::fs::canonicalize(folder)
        .ok()
        .and_then(|f| Dir::open(&f).ok());
    let bundles = opened
        .and_then(|f| f.subdir(".switchyard").ok())
        .and_then(|s| s.subdir(BUNDLES).ok());
    if let Some(bundles) = bundles {
        if let Some(name) = noted(&bundles, &marker(id)) {
            remove(folder, &format!(".switchyard/{BUNDLES}/{name}"))?;
            let _ = bundles.unlink(&marker(id));
        }
    }
    tidy(folder);
    Ok(())
}

/// The folders of bundles that are there and complete, each with its files and their bytes.
pub fn folders(folder: &str) -> Vec<(String, u64, u64)> {
    let opened = std::fs::canonicalize(folder)
        .ok()
        .and_then(|f| Dir::open(&f).ok());
    let Some(bundles) = opened
        .and_then(|f| f.subdir(".switchyard").ok())
        .and_then(|s| s.subdir(BUNDLES).ok())
    else {
        return Vec::new();
    };
    let Ok(names) = bundles.names() else {
        return Vec::new();
    };
    let unfinished: HashSet<String> = names
        .iter()
        .filter(|n| n.to_string_lossy().starts_with(".unfinished-"))
        .filter_map(|n| noted(&bundles, n.to_str()?))
        .collect();
    let mut found: Vec<(String, u64, u64)> = names
        .iter()
        .filter_map(|n| n.to_str())
        .filter(|name| !unfinished.contains(*name))
        .filter_map(|name| {
            let bundle = bundles.subdir(name).ok()?;
            let (mut files, mut bytes) = (0, 0);
            count(&bundle, 0, &mut files, &mut bytes);
            Some((name.to_string(), files, bytes))
        })
        .collect();
    found.sort();
    found
}

fn count(dir: &Dir, depth: usize, files: &mut u64, bytes: &mut u64) {
    for name in dir.names().unwrap_or_default() {
        let Some(name) = name.to_str() else {
            continue;
        };
        if depth == 0 && name == SUMMARY {
            continue;
        }
        if let Ok(below) = dir.subdir(name) {
            if depth <= DEPTH {
                count(&below, depth + 1, files, bytes);
            }
        } else if let Ok(Some(file)) = dir.open_regular_for_read(name, u64::MAX) {
            *files += 1;
            *bytes += file.metadata().map_or(0, |m| m.len());
        }
    }
}

/// Unpacks a reserved archive and says what is in it. Cancelled or failed, it leaves nothing.
pub fn run(reserved: Reserved, id: &str, limits: Limits, control: Control) -> Bundle {
    let fresh = reserved.bundle(id);
    // What was written goes through the folder that was opened for it; the name goes only while
    // an empty folder stands there.
    let remove_folder = || {
        let _ = reserved.root.remove_contents();
        let _ = reserved.bundles.rmdir(&reserved.name);
    };
    let result = reserved
        .root
        .try_clone()
        .map_err(|e| Stop::Failed(text(e)))
        .and_then(|root| {
            let mut sink = Sink {
                root,
                limits,
                control: &control,
                bundle: fresh.clone(),
                folders: HashMap::new(),
                taken: HashSet::from([(String::new(), folded(SUMMARY))]),
                numbers: HashMap::new(),
                files: Vec::new(),
                seen: HashMap::new(),
                renamed: 0,
                written: 0,
                said_at: 0,
                entries: 0,
                whole: 0,
                notes: Vec::new(),
            };
            (control.report)(&sink.bundle);
            let unpacked = unpack(
                &mut sink,
                &reserved.archive,
                reserved.len,
                &reserved.file_name,
            );
            match unpacked {
                Ok(()) => {}
                Err(Stop::Limit(what)) => sink.bundle.stopped = Some(format!("stopped at {what}")),
                Err(Stop::Damaged) if sink.files.is_empty() => {
                    return Err(Stop::AsIs(
                        "The archive is damaged from the start: the agent got the file as it is."
                            .into(),
                    ))
                }
                Err(Stop::Damaged) => {
                    let whole = sink.whole;
                    sink.bundle.stopped =
                        Some(format!("the archive is damaged after entry {whole}"));
                }
                Err(other) => return Err(other),
            }
            if sink.renamed > 0 {
                sink.notes.push(format!(
                    "{} HEAD files were renamed to HEAD_: with them their folders would be git \
                     repositories, which run what their configuration says.",
                    thousands(sink.renamed)
                ));
            }
            let Sink {
                root,
                mut bundle,
                files,
                notes,
                ..
            } = sink;
            bundle.done = None;
            bundle.total = None;
            bundle.state = BundleState::Counting;
            (control.report)(&bundle);
            summary::fill(&mut bundle, &root, &files, control.cancel);
            bundle.notes.extend(notes);
            if control.cancel.load(Ordering::SeqCst) {
                return Err(Stop::Cancelled);
            }
            bundle.state = BundleState::Ready;
            let text_of = summary::markdown(&bundle);
            root.create_private(SUMMARY)
                .map_err(|e| Stop::Failed(text(e)))?
                .write_all(text_of.as_bytes())
                .map_err(|e| Stop::Failed(io_text(&e)))?;
            Ok(bundle)
        });
    let result = match result {
        Err(Stop::AsIs(reason)) => {
            remove_folder();
            let mut bundle = fresh.clone();
            bundle.name = reserved.file_name.clone();
            give_as_is(&reserved, bundle, reason, &control)
        }
        other => other,
    };
    let done = match result {
        Ok(bundle) => bundle,
        Err(stop) => {
            remove_folder();
            match stop {
                Stop::Cancelled => finished(fresh, BundleState::Cancelled, None),
                Stop::Failed(reason) => finished(fresh, BundleState::Failed, Some(reason)),
                _ => finished(
                    fresh,
                    BundleState::Failed,
                    Some("it could not be read".into()),
                ),
            }
        }
    };
    let _ = reserved.bundles.unlink(&marker(id));
    (control.report)(&done);
    done
}
