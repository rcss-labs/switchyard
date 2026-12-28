//! Reads the conversations of Claude Code, Codex and OpenCode as entries, for search and for the
//! history file of a switch. The files are only read.

pub mod history;
pub mod opencode;
pub mod parse;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::io::{self, BufRead};
use switchyard_proto::{AgentKind, MessageKind};

/// A longer line is not kept: it is a picture, or the output of a tool.
pub const LINE_BYTES: usize = 8 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Who {
    Owner,
    Agent,
    Command,
    Output,
    /// Not in the record: the text says what is not there.
    Missing,
}

/// No `Debug`: the text is conversation text.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub at: Option<DateTime<Utc>>,
    pub who: Who,
    pub text: String,
}

/// Reads every entry of a conversation file, in order, and passes each to `each`. A last line
/// without its end is left out.
pub fn read(
    agent: AgentKind,
    mut from: impl BufRead,
    each: &mut dyn FnMut(Entry),
) -> io::Result<()> {
    if agent == AgentKind::Opencode {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "OpenCode conversations are not read from a file",
        ));
    }
    let mut line = Vec::new();
    loop {
        match take_line(&mut from, &mut line)? {
            Taken::Line => {
                for entry in entries_of_line(agent, &line) {
                    each(entry);
                }
            }
            Taken::TooLong => each(missing(None, "a line longer than 8 MB")),
            Taken::Unfinished | Taken::End => return Ok(()),
        }
    }
}

enum Taken {
    /// A whole line, its end included, is in the buffer.
    Line,
    /// A line over `LINE_BYTES`; its bytes were not kept.
    TooLong,
    /// The file ended in the middle of a line.
    Unfinished,
    /// The file ended after its last line.
    End,
}

/// Takes the next line into `line` without holding more than `LINE_BYTES` of it.
fn take_line(reader: &mut impl BufRead, line: &mut Vec<u8>) -> io::Result<Taken> {
    line.clear();
    let mut too_long = false;
    let mut started = false;
    loop {
        let buffer = reader.fill_buf()?;
        if buffer.is_empty() {
            return Ok(if started {
                Taken::Unfinished
            } else {
                Taken::End
            });
        }
        started = true;
        let end = buffer.iter().position(|b| *b == b'\n');
        let length = end.map_or(buffer.len(), |at| at + 1);
        if !too_long && line.len() + length > LINE_BYTES {
            too_long = true;
            *line = Vec::new();
        }
        if !too_long {
            line.extend_from_slice(&buffer[..length]);
        }
        reader.consume(length);
        if end.is_some() {
            return Ok(if too_long {
                Taken::TooLong
            } else {
                Taken::Line
            });
        }
    }
}

fn entries_of_line(agent: AgentKind, bytes: &[u8]) -> Vec<Entry> {
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(bytes) else {
        return vec![missing(None, "a line that could not be understood")];
    };
    let Some(line) = parse::from_value(agent, &value) else {
        return Vec::new();
    };
    let at = line.at;
    let messages = line.messages.into_iter().map(|(kind, text)| Entry {
        at,
        who: match kind {
            MessageKind::Owner => Who::Owner,
            MessageKind::Agent => Who::Agent,
            MessageKind::Command => Who::Command,
            MessageKind::Output => Who::Output,
        },
        text,
    });
    let missing_parts = line.missing.into_iter().map(|text| missing(at, &text));
    messages.chain(missing_parts).collect()
}

fn missing(at: Option<DateTime<Utc>>, text: &str) -> Entry {
    Entry {
        at,
        who: Who::Missing,
        text: text.to_string(),
    }
}
