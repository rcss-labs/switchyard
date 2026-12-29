//! The history file of a switch: every entry of the engines' conversations in order, as Markdown
//! with fixed headings, so that an engine can search it and read a part.

use crate::{Entry, Who};
use chrono::{DateTime, Utc};
use std::io::{self, Write};

#[derive(Debug, Clone)]
pub struct Part {
    pub agent_name: String,
    pub from: Option<DateTime<Utc>>,
    pub to: Option<DateTime<Utc>>,
}

pub struct Writer<W: Write> {
    out: W,
    count: u32,
    agent_name: Option<String>,
}

impl<W: Write> Writer<W> {
    /// Writes the head: the title and when each engine worked.
    pub fn new(mut out: W, title: &str, parts: &[Part]) -> io::Result<Self> {
        writeln!(out, "# History of {}", one_line(title))?;
        for part in parts {
            writeln!(
                out,
                "{}: {} to {}",
                one_line(&part.agent_name),
                when_day(part.from),
                when_day(part.to)
            )?;
        }
        writeln!(
            out,
            "Each entry begins with \"### [number] who, time\". Its text stands between lines of ~ signs."
        )?;
        Ok(Writer {
            out,
            count: 0,
            agent_name: None,
        })
    }

    /// Starts the entries of one engine.
    pub fn part(&mut self, agent_name: &str) -> io::Result<()> {
        let name = one_line(agent_name);
        writeln!(self.out, "\n## {name}\n")?;
        self.agent_name = Some(name);
        Ok(())
    }

    /// Writes a line between entries that is none of them.
    pub fn note(&mut self, text: &str) -> io::Result<()> {
        writeln!(self.out, "> {}\n", one_line(text))
    }

    /// Writes one entry and returns its number, which counts over all parts.
    pub fn entry(&mut self, entry: &Entry) -> io::Result<u32> {
        let who = match entry.who {
            Who::Owner => "User".to_string(),
            Who::Agent => self.agent_name.clone().ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidInput, "an entry came before its part")
            })?,
            Who::Command => "Command".to_string(),
            Who::Output => "Output".to_string(),
            Who::Missing => "Missing".to_string(),
        };
        self.count += 1;
        writeln!(
            self.out,
            "### [{}] {}, {}",
            self.count,
            who,
            when_second(entry.at)
        )?;
        let fence = fence_for(&entry.text);
        writeln!(self.out, "{fence}")?;
        self.out.write_all(entry.text.as_bytes())?;
        if !entry.text.is_empty() && !entry.text.ends_with('\n') {
            self.out.write_all(b"\n")?;
        }
        writeln!(self.out, "{fence}\n")?;
        Ok(self.count)
    }

    /// Writes a text that is kept whole beside the conversations; it is no entry.
    pub fn aside(&mut self, label: &str, text: &str) -> io::Result<()> {
        aside(&mut self.out, label, text)
    }

    /// Flushes the file and returns how many entries it holds.
    pub fn finish(mut self) -> io::Result<u32> {
        self.out.flush()?;
        Ok(self.count)
    }
}

/// The text of `Writer::aside`, also for a history that is written already.
pub fn aside(out: &mut impl Write, label: &str, text: &str) -> io::Result<()> {
    let fence = fence_for(text);
    let newline = if text.ends_with('\n') { "" } else { "\n" };
    writeln!(
        out,
        "## {}\n\n{fence}\n{text}{newline}{fence}\n",
        one_line(label)
    )
}

/// One `~` more than the longest run of `~` anywhere in the text, and at least four, so that no
/// line of the text can close the fence, indented or not.
pub fn fence_for(text: &str) -> String {
    let mut longest = 0;
    let mut run = 0;
    for byte in text.bytes() {
        run = if byte == b'~' { run + 1 } else { 0 };
        longest = longest.max(run);
    }
    "~".repeat(longest.max(3) + 1)
}

/// A heading must stay on one line.
fn one_line(text: &str) -> String {
    text.replace(['\r', '\n'], " ")
}

fn when_day(at: Option<DateTime<Utc>>) -> String {
    at.map_or("unknown".to_string(), |at| {
        at.format("%Y-%m-%d %H:%M UTC").to_string()
    })
}

fn when_second(at: Option<DateTime<Utc>>) -> String {
    at.map_or("unknown time".to_string(), |at| {
        at.format("%Y-%m-%d %H:%M:%S").to_string()
    })
}
