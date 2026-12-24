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
use std::path::{Path, PathBuf};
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
    bundles: PathBuf,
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

/// A name as a disk may compare it: without case, and in one Unicode form.
fn folded(name: &str) -> String {
    name.nfc().flat_map(char::to_lowercase).nfc().collect()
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
            match part.eq_ignore_ascii_case(".git") {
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
    files: Vec<Written>,
    /// Bytes written, also of files that were removed again.
    written: u64,
    said_at: u64,
    entries: u64,
    /// The entries that were read to their end.
    whole: u64,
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
                    let mut number = 0;
                    let name = loop {
                        number += 1;
                        let name = numbered(part, number);
                        if self.taken.contains(&(parent.clone(), folded(&name))) {
                            continue;
                        }
                        match here.mkdir(&name) {
                            Ok(()) => break name,
                            // The disk takes it for another one.
                            Err(WorkspaceError::DestinationExists(_)) => continue,
                            Err(e) => return Err(failed(e)),
                        }
                    };
                    self.taken.insert((parent, folded(&name)));
                    self.folders.insert(key, name.clone());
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
        let mut number = 0;
        let (name, mut file) = loop {
            number += 1;
            let name = numbered(last, number);
            if self.taken.contains(&(parent.clone(), folded(&name))) {
                continue;
            }
            match dir.create_private(&name) {
                Ok(file) => break (name, file),
                Err(WorkspaceError::DestinationExists(_)) => continue,
                Err(e) => return Err(Stop::Failed(text(e)).into()),
            }
        };
        self.taken.insert((parent, folded(&name)));
        chosen.push(name);
        let at = self.files.len();
        self.files.push(Written {
            parts: chosen,
            bytes: 0,
        });
        self.bundle.files += 1;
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
        let (above, name) = (&parts[..parts.len() - 1], &name[..name.len() - 3]);
        let packed = self
            .reopen(above)
            .and_then(|d| d.open_regular_for_read(&parts[parts.len() - 1], u64::MAX))
            .map_err(|e| Stop::Failed(text(e)))?;
        let Some(packed) = packed else {
            return Ok(());
        };
        // Beside it: the folder it is in has its chosen name already.
        let dir = self.reopen(above).map_err(|e| Stop::Failed(text(e)))?;
        match self.write_into(dir, above.to_vec(), name, &mut MultiGzDecoder::new(packed)) {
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
    let kind = entry.mode & u32::from(libc::S_IFMT);
    let is = |mode: libc::mode_t| kind == u32::from(mode);
    if is(libc::S_IFLNK) {
        sink.left_out(LeftOutReason::Link, &entry.name, 1);
        return Ok(());
    }
    if kind != 0 && !is(libc::S_IFREG) && !is(libc::S_IFDIR) {
        sink.left_out(LeftOutReason::NotAFile, &entry.name, 1);
        return Ok(());
    }
    if is(libc::S_IFDIR) || entry.name.ends_with(['/', '\\']) || parts.is_empty() {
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

fn unpack_tar(sink: &mut Sink, from: impl Read) -> Result<(), Stop> {
    let budget = Rc::new(Cell::new(TAR_HEADERS));
    let cancel = sink.control.cancel;
    let mut archive = tar::Archive::new(Budget {
        from,
        left: budget.clone(),
        cancel,
    });
    let mut entries = archive.entries().map_err(|_| Stop::Damaged)?;
    // Data of entries that were not wanted is decompressed too, so it counts.
    let mut declared = 0u64;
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
        let name = String::from_utf8_lossy(&entry.path_bytes()).into_owned();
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
            declared = declared.saturating_add(physical);
            if declared > sink.limits.total {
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
    there: &Path,
    mut make: impl FnMut(&str) -> crate::Result<T>,
) -> Result<(String, T), String> {
    let taken: HashSet<String> = std::fs::read_dir(there)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| folded(&e.file_name().to_string_lossy()))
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
    let there = folder.join(".switchyard").join(BUNDLES);
    let file_name = plain(name);
    let (name, ()) = first_free(&folder_name(&file_name), &there, |n| bundles.mkdir(n))?;
    Ok(Reserved {
        archive,
        len,
        file_name,
        name,
        state,
        bundles: there,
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
    let there = reserved.bundles.with_file_name(ATTACHMENTS);
    let (name, mut to) =
        first_free(&reserved.file_name, &there, |n| dir.create_private(n)).map_err(failed)?;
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
    let Ok(folder) = std::fs::canonicalize(folder) else {
        return Ok(());
    };
    let state = Dir::open(&folder).and_then(|d| d.subdir(".switchyard"));
    let Ok(state) = state else {
        return Ok(());
    };
    let Ok(dir) = state.subdir(kind) else {
        return Ok(());
    };
    let dir_path = folder.join(".switchyard").join(kind);
    let gone = |e: io::Result<()>| match e {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(io_text(&e)),
        _ => Ok(()),
    };
    match kind {
        // Does not follow a link, neither here nor below.
        BUNDLES if dir.subdir(name).is_ok() => gone(std::fs::remove_dir_all(dir_path.join(name)))?,
        _ => gone(dir.unlink(name).map_err(|e| match e {
            WorkspaceError::Io(e) => e,
            e => io::Error::other(e.to_string()),
        }))?,
    }
    tidy(&folder.to_string_lossy());
    Ok(())
}

/// Removes the folders of bundles that hold nothing any more, so that nothing of Switchyard's is
/// left behind in a folder of the owner.
pub fn tidy(folder: &str) {
    let Ok(folder) = std::fs::canonicalize(folder) else {
        return;
    };
    let Ok(state) = Dir::open(&folder).and_then(|d| d.subdir(".switchyard")) else {
        return;
    };
    let state_path = folder.join(".switchyard");
    for kind in [BUNDLES, ATTACHMENTS] {
        let Ok(dir) = state.subdir(kind) else {
            continue;
        };
        let path = state_path.join(kind);
        let only_hidden = std::fs::read_dir(&path)
            .is_ok_and(|entries| entries.flatten().all(|e| e.file_name() == HIDE));
        if only_hidden {
            let _ = dir.unlink(HIDE);
            // Only when empty.
            let _ = std::fs::remove_dir(path);
        }
    }
    let _ = std::fs::remove_dir(state_path);
}

/// Unpacks a reserved archive and says what is in it. Cancelled or failed, it leaves nothing.
pub fn run(reserved: Reserved, id: &str, limits: Limits, control: Control) -> Bundle {
    let fresh = reserved.bundle(id);
    let root_path = reserved.bundles.join(&reserved.name);
    let remove_folder = || drop(std::fs::remove_dir_all(&root_path));
    let result = Dir::open(&root_path)
        .map_err(|e| Stop::Failed(text(e)))
        .and_then(|root| {
            let mut sink = Sink {
                root,
                limits,
                control: &control,
                bundle: fresh.clone(),
                folders: HashMap::new(),
                taken: HashSet::from([(String::new(), folded(SUMMARY))]),
                files: Vec::new(),
                written: 0,
                said_at: 0,
                entries: 0,
                whole: 0,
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
            let Sink {
                root,
                mut bundle,
                files,
                ..
            } = sink;
            bundle.done = None;
            bundle.total = None;
            bundle.state = BundleState::Counting;
            (control.report)(&bundle);
            summary::fill(&mut bundle, &root, &files, control.cancel);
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
    (control.report)(&done);
    done
}
