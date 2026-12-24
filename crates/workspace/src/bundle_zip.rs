//! The part of the zip format that a support bundle needs: the list at the end of the file, read
//! one record at a time so that a list of millions takes no memory, and stored or deflated data.
//! No size a record declares is taken for the size of what comes out.

use std::fs::File;
use std::io::{self, Read};
use std::os::unix::fs::FileExt;

const END: &[u8] = b"PK\x05\x06";
const END_64: &[u8] = b"PK\x06\x06";
const LOCATOR_64: &[u8] = b"PK\x06\x07";
const RECORD: &[u8] = b"PK\x01\x02";
const LOCAL: &[u8] = b"PK\x03\x04";

pub(crate) const STORED: u16 = 0;
pub(crate) const DEFLATED: u16 = 8;

/// A part of a file, read at its own place, so that several can be read at once.
pub(crate) struct Span<'a> {
    file: &'a File,
    at: u64,
    end: u64,
}

impl<'a> Span<'a> {
    pub(crate) fn new(file: &'a File, at: u64, len: u64) -> Self {
        Span {
            file,
            at,
            end: at.saturating_add(len),
        }
    }
}

impl Read for Span<'_> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        let left = self.end.saturating_sub(self.at).min(out.len() as u64) as usize;
        let n = self.file.read_at(&mut out[..left], self.at)?;
        self.at += n as u64;
        Ok(n)
    }
}

fn bytes_at<const N: usize>(file: &File, at: u64) -> Option<[u8; N]> {
    let mut out = [0; N];
    file.read_exact_at(&mut out, at).ok()?;
    Some(out)
}

fn u16_at(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([b[at], b[at + 1]])
}

fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

fn u64_at(b: &[u8], at: usize) -> u64 {
    u64::from(u32_at(b, at)) | u64::from(u32_at(b, at + 4)) << 32
}

/// Where the list of entries is.
pub(crate) struct Zip {
    start: u64,
    end: u64,
    /// Bytes in front of the archive, as of a program that unpacks itself.
    before: u64,
}

pub(crate) struct Entry {
    pub name: String,
    pub method: u16,
    pub encrypted: bool,
    /// The Unix mode, when the archive was made on Unix; else 0.
    pub mode: u32,
    pub crc: u32,
    packed: u64,
    header: u64,
}

/// `None` when the file has no list that can be found: cut off, or no zip at all.
pub(crate) fn open(file: &File, len: u64) -> Option<Zip> {
    let tail_len = len.min(22 + 0xffff);
    let mut tail = vec![0; tail_len as usize];
    file.read_exact_at(&mut tail, len - tail_len).ok()?;
    let found = (0..=tail.len().checked_sub(22)?)
        .rev()
        .find(|&i| tail[i..].starts_with(END))?;
    let at = len - tail_len + found as u64;
    let end = &tail[found..found + 22];
    let (mut size, mut offset) = (u64::from(u32_at(end, 12)), u64::from(u32_at(end, 16)));
    let mut stop = at;
    let wide = u16_at(end, 10) == 0xffff || size == 0xffff_ffff || offset == 0xffff_ffff;
    let locator = at.checked_sub(20).and_then(|p| bytes_at::<20>(file, p));
    if let Some(locator) = locator.filter(|l| wide && l.starts_with(LOCATOR_64)) {
        // The record is where the locator says, or right before the locator.
        let said = u64_at(&locator, 8);
        let (place, record) = [Some(said), at.checked_sub(76)]
            .into_iter()
            .flatten()
            .find_map(|p| {
                let record = bytes_at::<56>(file, p)?;
                record.starts_with(END_64).then_some((p, record))
            })?;
        (size, offset, stop) = (u64_at(&record, 40), u64_at(&record, 48), place);
    }
    let start = stop.checked_sub(size)?;
    Some(Zip {
        start,
        end: stop,
        before: start.checked_sub(offset)?,
    })
}

impl Zip {
    /// The entries in the order of the list. An error ends it: the list is damaged there.
    pub(crate) fn entries<'a>(&self, file: &'a File) -> Entries<'a> {
        Entries {
            list: io::BufReader::new(Span::new(file, self.start, self.end - self.start)),
            left: self.end - self.start,
        }
    }

    /// The bytes of an entry as they are stored.
    pub(crate) fn data<'a>(&self, file: &'a File, entry: &Entry) -> Option<Span<'a>> {
        let at = self.before.checked_add(entry.header)?;
        let header = bytes_at::<30>(file, at).filter(|h| h.starts_with(LOCAL))?;
        let skip = 30 + u64::from(u16_at(&header, 26)) + u64::from(u16_at(&header, 28));
        Some(Span::new(file, at.checked_add(skip)?, entry.packed))
    }
}

/// The second half of code page 437, which names have that are not said to be UTF-8.
const CP437: &str = "ÇüéâäàåçêëèïîìÄÅÉæÆôöòûùÿÖÜ¢£¥₧ƒáíóúñÑªº¿⌐¬½¼¡«»░▒▓│┤╡╢╖╕╣║╗╝╜╛┐└┴┬├─┼╞╟╚╔╩╦╠═╬╧╨╤╥╙╘╒╓╫╪┘┌█▄▌▐▀αßΓπΣσµτΦΘΩδ∞φε∩≡±≥≤⌠⌡÷≈°∙·√ⁿ²■\u{a0}";

/// Much writes UTF-8 and does not say so, so what reads as UTF-8 is taken for it.
fn name_of(bytes: &[u8], utf8: bool) -> String {
    match std::str::from_utf8(bytes) {
        Ok(name) => name.into(),
        Err(_) if utf8 => String::from_utf8_lossy(bytes).into_owned(),
        Err(_) => {
            let high: Vec<char> = CP437.chars().collect();
            bytes
                .iter()
                .map(|&b| match b {
                    0..=0x7f => char::from(b),
                    _ => high[usize::from(b - 0x80)],
                })
                .collect()
        }
    }
}

pub(crate) struct Entries<'a> {
    list: io::BufReader<Span<'a>>,
    left: u64,
}

impl Entries<'_> {
    fn record(&mut self) -> io::Result<Entry> {
        let damaged = || io::Error::new(io::ErrorKind::InvalidData, "damaged list");
        let mut fixed = [0; 46];
        self.list.read_exact(&mut fixed)?;
        if !fixed.starts_with(RECORD) {
            return Err(damaged());
        }
        let lengths = [28, 30, 32].map(|at| usize::from(u16_at(&fixed, at)));
        let total: usize = lengths.iter().sum();
        let mut rest = vec![0; total];
        self.list.read_exact(&mut rest)?;
        self.left = self
            .left
            .checked_sub(46 + total as u64)
            .ok_or_else(damaged)?;
        let (name, rest) = rest.split_at(lengths[0]);
        let mut extra = &rest[..lengths[1]];
        let size = u32_at(&fixed, 24);
        let mut packed = u64::from(u32_at(&fixed, 20));
        let mut header = u64::from(u32_at(&fixed, 42));
        while extra.len() >= 4 {
            let (id, len) = (u16_at(extra, 0), usize::from(u16_at(extra, 2)));
            let Some(mut field) = extra.get(4..4 + len) else {
                break;
            };
            extra = &extra[4 + len..];
            if id != 1 {
                continue;
            }
            let mut next = || {
                let value = field.get(..8).map(|v| u64_at(v, 0));
                field = field.get(8..).unwrap_or_default();
                value.ok_or_else(damaged)
            };
            // Only what did not fit is here, in this order.
            if size == u32::MAX {
                next()?;
            }
            if packed == u64::from(u32::MAX) {
                packed = next()?;
            }
            if header == u64::from(u32::MAX) {
                header = next()?;
            }
        }
        let unix = u16_at(&fixed, 4) >> 8 == 3;
        Ok(Entry {
            name: name_of(name, u16_at(&fixed, 8) & 0x800 != 0),
            method: u16_at(&fixed, 10),
            encrypted: u16_at(&fixed, 8) & 1 != 0,
            mode: if unix { u32_at(&fixed, 38) >> 16 } else { 0 },
            crc: u32_at(&fixed, 16),
            packed,
            header,
        })
    }
}

impl Iterator for Entries<'_> {
    type Item = io::Result<Entry>;
    fn next(&mut self) -> Option<Self::Item> {
        if self.left == 0 {
            return None;
        }
        let record = self.record();
        if record.is_err() {
            self.left = 0;
        }
        Some(record)
    }
}
