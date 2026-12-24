//! The words of the "Files" panel. Paths are the agent's: plain, control characters escaped.

use crate::copies::visible;
use crate::viewmodel::relative_time;
use chrono::{DateTime, Utc};
use switchyard_proto::*;

/// What `sessions.files` is asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilesKey {
    pub id: String,
    pub against: Against,
    pub query: String,
}

impl FilesKey {
    pub fn new(id: &str) -> FilesKey {
        FilesKey {
            id: id.into(),
            against: Against::default(),
            query: String::new(),
        }
    }
}

pub const AGAINST: [(Against, &str); 3] = [
    (Against::Near, "Files next to those it worked on"),
    (Against::Given, "Files you gave it"),
    (Against::All, "The whole repository"),
];

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum List {
    #[default]
    Read,
    Changed,
    Created,
    Unread,
    Never,
}

impl List {
    pub const ALL: [List; 5] = [
        List::Read,
        List::Changed,
        List::Created,
        List::Unread,
        List::Never,
    ];
}

/// The labels of the five lists, with how many each has.
pub fn counts(files: &SeenFiles) -> [String; 5] {
    let more = files.more.clone().unwrap_or_default();
    let count = |sent: usize, more: u32| sent as u64 + u64::from(more);
    [
        match files.reads_known {
            true => format!("Read {}", count(files.read.len(), more.read)),
            false => "Read: not known".into(),
        },
        format!("Changed {}", count(files.changed.len(), more.changed)),
        format!("Created {}", count(files.created.len(), more.created)),
        format!("Changed without reading {}", files.unread_changed.len()),
        match files.never_known {
            true => format!("Never opened {}", files.never_total),
            false => "Never opened: not known".into(),
        },
    ]
}

/// The sentences above a list.
pub fn note(files: &SeenFiles, list: List) -> String {
    let mut parts = vec![];
    if !files.reads_known {
        parts.push(
            "Codex reads through shell commands; Switchyard cannot see which files.".to_string(),
        );
    } else {
        parts.push("Reads through shell commands are not seen.".into());
    }
    if let Some(since) = files.since {
        let since = since.with_timezone(&chrono::Local);
        parts.push(format!("Counted since {}.", since.format("%-d %B, %H:%M")));
    }
    let more = files.more.clone().unwrap_or_default();
    let hidden = match list {
        List::Read => more.read,
        List::Changed => more.changed,
        List::Created => more.created,
        List::Never => more.never,
        List::Unread => 0,
    };
    if list == List::Never && !files.never_known {
        parts.push("Which files were never opened cannot be told.".into());
    }
    for said in &files.notes {
        let said = visible(said);
        if !parts.contains(&said) {
            parts.push(said);
        }
    }
    if hidden > 0 {
        parts.push(format!("{hidden} more are not shown: search for them."));
    }
    parts.join(" ")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileRow {
    /// Set by the screen from `can_open`.
    pub open: bool,
    pub shown: String,
    pub facts: String,
    pub outside: bool,
    /// The path to open and to copy.
    pub full: String,
    /// "Tell the agent", on a file it never opened.
    pub tell: Option<String>,
}

fn row(path: &str, folder: &str, mut facts: Vec<String>) -> FileRow {
    let outside = path.starts_with('/');
    if outside {
        facts.insert(0, "outside the folder".into());
    }
    FileRow {
        shown: visible(path),
        facts: facts.join(" \u{b7} "),
        outside,
        full: match outside {
            true => path.into(),
            false => format!("{}/{path}", folder.trim_end_matches('/')),
        },
        tell: None,
        open: false,
    }
}

fn times(file: &SeenFile, folder: &str, now: DateTime<Utc>) -> FileRow {
    let mut facts = vec![];
    if file.by_command {
        facts.push("changed by a command".to_string());
    }
    match file.times {
        0 => {}
        1 => facts.push("once".into()),
        n => facts.push(format!("{n} times")),
    }
    if file.partial {
        facts.push("in part".into());
    }
    if let (Some(first), Some(last)) = (file.first_at, file.last_at) {
        let (first, last) = (relative_time(first, now), relative_time(last, now));
        facts.push(match first == last {
            true => first,
            false => format!("first {first}, last {last}"),
        });
    }
    if !file.workers.is_empty() {
        let workers: Vec<String> = file.workers.iter().map(|w| visible(w)).collect();
        facts.push(format!("by {}", workers.join(", ")));
    }
    row(&file.path, folder, facts)
}

/// The rows of one list, for an agent that works in `folder`.
pub fn rows(files: &SeenFiles, list: List, folder: &str, now: DateTime<Utc>) -> Vec<FileRow> {
    let of = |list: &[SeenFile]| list.iter().map(|f| times(f, folder, now)).collect();
    match list {
        List::Read => of(&files.read),
        List::Changed => of(&files.changed),
        List::Created => of(&files.created),
        List::Unread => files
            .unread_changed
            .iter()
            .map(|p| row(p, folder, vec![]))
            .collect(),
        List::Never => files
            .never
            .iter()
            .filter(|_| files.never_known)
            .map(|p| FileRow {
                tell: Some(format!("Read {} before you go on.", visible(p))),
                ..row(p, folder, vec![])
            })
            .collect(),
    }
}

/// "Open" is offered for an agent of this computer whose folder is known.
pub fn can_open(host: &str, folder: &str) -> bool {
    !crate::otherhosts::elsewhere(host) && !folder.is_empty()
}
