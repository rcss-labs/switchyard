//! "What agents should know" (docs/api.md, "Say it once"): the entries of a project and what the
//! owner does with them. Every text is plain text, never markup.

use crate::state::AppState;
use crate::RpcError;
use std::collections::{BTreeMap, BTreeSet};
use switchyard_proto::*;

/// The repositories of this computer that "What agents should know" is offered for.
pub fn projects(state: &AppState) -> Vec<String> {
    if !state.has(CAPABILITY_TEACH) {
        return vec![];
    }
    let mut paths: Vec<String> = state
        .agents
        .values()
        .filter(|s| s.host == "local")
        .filter_map(|s| s.repo_path.clone())
        .filter(|path| !path.is_empty())
        .collect();
    paths.sort();
    paths.dedup();
    paths
}

fn key(project: &str, id: &str) -> (String, String) {
    (project.to_string(), id.to_string())
}

/// What has become of an entry; nothing for one that waits for the owner.
pub fn state_words(entry: &TeachEntry) -> Option<String> {
    Some(match entry.state {
        TeachEntryState::Open | TeachEntryState::Refused => return None,
        TeachEntryState::Adding => "Adding\u{2026}".into(),
        TeachEntryState::Branch => format!(
            "On branch {}: merge it",
            entry.branch.as_deref().unwrap_or("switchyard/agents-know")
        ),
        TeachEntryState::PullRequest => match entry
            .pull_url
            .as_deref()
            .and_then(|url| url.rsplit('/').next())
            .filter(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
        {
            Some(number) => format!("In pull request #{number}"),
            None => "In a pull request".into(),
        },
        TeachEntryState::Merged => "Agents know it".into(),
        TeachEntryState::AlreadyThere => "Already there".into(),
    })
}

/// "1 agent", "4 agents".
pub fn agents(conversations: u32) -> String {
    match conversations {
        1 => "1 agent".into(),
        n => format!("{n} agents"),
    }
}

/// What the owner changed and what is on its way, by project and entry.
#[derive(Debug, Default)]
pub struct Drafts {
    lines: BTreeMap<(String, String), String>,
    busy: BTreeSet<(String, String)>,
    errors: BTreeMap<(String, String), String>,
}

impl Drafts {
    /// The line as the field shows it: the owner's, while the entry is open.
    pub fn line(&self, project: &str, entry: &TeachEntry) -> String {
        let mine = self.lines.get(&key(project, &entry.id));
        mine.filter(|_| entry.state == TeachEntryState::Open)
            .unwrap_or(&entry.line)
            .clone()
    }

    pub fn set_line(&mut self, project: &str, entry: &TeachEntry, line: &str) {
        if self.line(project, entry) == line {
            return;
        }
        let key = key(project, &entry.id);
        self.errors.remove(&key);
        self.lines.insert(key, line.to_string());
    }

    pub fn is_busy(&self, project: &str, id: &str) -> bool {
        self.busy.contains(&key(project, id))
    }

    pub fn error(&self, project: &str, id: &str) -> Option<&str> {
        self.errors.get(&key(project, id)).map(String::as_str)
    }

    /// Only a line the owner changed is sent: otherwise the proposed one is Core's own.
    pub fn begin_add(&mut self, project: &str, entry: &TeachEntry) -> Option<TeachAdd> {
        let key = key(project, &entry.id);
        // A branch that could not be pushed is added again.
        let line = self
            .lines
            .get(&key)
            .filter(|line| entry.state == TeachEntryState::Open && **line != entry.line);
        let line = line.cloned();
        if !self.busy.insert(key.clone()) {
            return None;
        }
        self.errors.remove(&key);
        Some(TeachAdd {
            project: project.to_string(),
            id: entry.id.clone(),
            line,
        })
    }

    pub fn begin_refuse(&mut self, project: &str, id: &str, undo: bool) -> Option<TeachRefuse> {
        let key = key(project, id);
        if !self.busy.insert(key.clone()) {
            return None;
        }
        self.errors.remove(&key);
        Some(TeachRefuse {
            project: project.to_string(),
            id: id.to_string(),
            undo,
        })
    }

    pub fn done(&mut self, project: &str, id: &str, result: Result<(), &RpcError>) {
        let key = key(project, id);
        self.busy.remove(&key);
        if let Err(error) = result {
            self.errors.insert(key, error.to_string());
        }
    }

    /// A changed line of an entry that can still be added counts when the app quits.
    pub fn has_typed_text(&self, views: &BTreeMap<String, TeachView>) -> bool {
        self.lines.iter().any(|((project, id), line)| {
            views.get(project).is_some_and(|view| {
                view.entries.iter().any(|entry| {
                    entry.id == *id && entry.state == TeachEntryState::Open && entry.line != *line
                })
            })
        })
    }
}

#[cfg(test)]
mod tests;
