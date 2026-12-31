//! The routines, in a file of their own that is written as `templates.json` is.

use super::super::templates::{aside, write};
use super::folder::ToolSettings;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use switchyard_proto::{RoutineInput, RoutineProposal};

/// The fields this version writes. Others of a later version stay as they are.
const FIELDS: [&str; 16] = [
    "id",
    "name",
    "prompt",
    "schedule",
    "agent",
    "host",
    "workspace",
    "connections",
    "remote_control",
    "enabled",
    "approved",
    "handled_until",
    "proposal",
    "gone",
    "tool_settings",
    "tool_settings_told",
];

/// A routine as it is stored.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct Entry {
    #[serde(flatten)]
    pub routine: RoutineInput,
    pub enabled: bool,
    pub approved: bool,
    /// The occurrences up to here are dealt with.
    pub handled_until: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposal: Option<RoutineProposal>,
    /// The names of its connections that were deleted, by their ids.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub gone: BTreeMap<String, String>,
    /// What the owner accepted of the tool settings in its own folder.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub tool_settings: ToolSettings,
    /// Those that they were told of since: a run by hand accepts these.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_settings_told: Option<ToolSettings>,
}

impl Entry {
    pub(super) fn id(&self) -> &str {
        self.routine.id.as_deref().unwrap_or_default()
    }
}

pub(super) struct Book {
    file: PathBuf,
    /// As they stand in the file, so that what only a later version reads is written back.
    list: Mutex<Vec<Value>>,
    /// The file is there and could not be read at all: nothing may be written over it.
    unread: bool,
    /// What the owner has to be told about the file, since this start.
    problem: Option<String>,
}

fn read(entry: &Value) -> Option<Entry> {
    serde_json::from_value(entry.clone()).ok()
}

impl Book {
    pub(super) fn load(data_dir: &Path) -> Self {
        let file = data_dir.join("routines.json");
        let mut unread = false;
        let mut problem = None;
        let cannot_change = |why: &str| {
            let file = file.display();
            Some(format!("The routines cannot be {why}. The file is {file}."))
        };
        let list = match std::fs::read(&file) {
            Ok(text) => serde_json::from_slice(&text).unwrap_or_else(|e| {
                // Not the reason whole: it can quote a prompt.
                tracing::warn!("routines.json cannot be read, line {}", e.line());
                let kept = aside(&file);
                if std::fs::rename(&file, &kept).is_err() {
                    unread = true;
                    problem = cannot_change("read, so none runs and none can be saved");
                } else {
                    unread = write(&file, &[]).is_err();
                    problem = Some(format!(
                        "The routines could not be read, so none of them runs. The file is \
                         kept as {}.",
                        kept.display()
                    ));
                }
                Vec::new()
            }),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(e) => {
                tracing::warn!("routines.json cannot be read: {e}");
                unread = true;
                problem = cannot_change("read, so none runs and none can be saved");
                Vec::new()
            }
        };
        Self {
            file,
            list: Mutex::new(list),
            unread,
            problem,
        }
    }

    pub(super) fn problem(&self) -> Option<&str> {
        self.problem.as_deref()
    }

    /// Those that this version can read.
    pub(super) fn all(&self) -> Vec<Entry> {
        self.list.lock().unwrap().iter().filter_map(read).collect()
    }

    pub(super) fn get(&self, id: &str) -> Option<Entry> {
        self.all().into_iter().find(|e| e.id() == id)
    }

    fn write(&self, change: impl FnOnce(&mut Vec<Value>)) -> std::io::Result<()> {
        if self.unread {
            return Err(std::io::Error::other(
                "routines.json cannot be read, so it is not changed",
            ));
        }
        let mut list = self.list.lock().unwrap();
        let mut next = list.clone();
        change(&mut next);
        write(&self.file, &next)?;
        *list = next;
        Ok(())
    }

    /// Adds the routine, or replaces the one with its id.
    pub(super) fn put(&self, entry: &Entry) -> std::io::Result<()> {
        let mut new = serde_json::to_value(entry)?;
        self.write(|list| {
            let known = list.iter().position(|e| e["id"] == entry.id());
            match known {
                Some(at) => {
                    for (field, value) in list[at].as_object().into_iter().flatten() {
                        if !FIELDS.contains(&field.as_str()) {
                            new[field] = value.clone();
                        }
                    }
                    list[at] = new;
                }
                None => list.push(new),
            }
        })
    }

    pub(super) fn remove(&self, id: &str) -> std::io::Result<()> {
        self.write(|list| list.retain(|e| e["id"] != id))
    }
}
