//! The CLIs' own logs of a session: token totals per day, and whether a conversation exists. They
//! are read on the computer that has them; only totals leave it, never what was said.

use crate::gitrec::session_dir;
use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use switchyard_proto::{AgentKind, TokenUsage};
use switchyard_usage::{parse_claude_days, parse_codex_days, DayZone, PriceTable};

/// Per day: the total and the figures by model.
pub type DayTotals = BTreeMap<NaiveDate, (TokenUsage, BTreeMap<String, TokenUsage>)>;

/// A session whose usage is asked for.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UsageAsk {
    pub id: String,
    pub agent: AgentKind,
    /// The mark of what was read last; logs that still look like it are not read again.
    pub seen: Option<String>,
}

/// All of a session's days, so that they replace what is recorded: nothing is counted twice, and
/// what was written while nobody asked is in the next answer.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UsageRead {
    pub id: String,
    pub mark: String,
    pub days: DayTotals,
}

pub fn collect_rollouts(dir: &Path, depth: u8, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() && depth < 3 {
            collect_rollouts(&path, depth + 1, out);
        } else if kind.is_file()
            && path
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("rollout-") && n.ends_with(".jsonl"))
        {
            out.push(path);
        }
    }
}

/// Does Codex have this conversation in the session's private directory? A resume names the file.
pub fn has_conversation(session_dir: &Path, conversation: &str) -> bool {
    let ending = format!("-{conversation}.jsonl");
    let mut files = Vec::new();
    collect_rollouts(&session_dir.join(".switchyard/sessions"), 0, &mut files);
    files.iter().any(|f| {
        f.file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.ends_with(&ending))
    })
}

/// `<projects>/<project-dir>/<session-id>.jsonl`; Claude names the file after `--session-id`.
fn find_transcript(projects: &Path, session_id: &str) -> Option<PathBuf> {
    let file = format!("{session_id}.jsonl");
    std::fs::read_dir(projects)
        .ok()?
        .flatten()
        .map(|d| d.path().join(&file))
        .find(|p| p.is_file())
}

/// Claude: the transcript named after the session. Codex: the rollout files in the session's
/// private CODEX_HOME (`sessions/YYYY/MM/DD/rollout-*.jsonl`); after a resume there are several,
/// read in order as one log so cumulative totals carry on.
fn session_logs(home: &Path, data_dir: &Path, ask: &UsageAsk) -> Vec<PathBuf> {
    // a plain id, or no file at all
    let Some(dir) = session_dir(data_dir, &ask.id) else {
        return Vec::new();
    };
    match ask.agent {
        AgentKind::Claude => find_transcript(&home.join(".claude/projects"), &ask.id)
            .into_iter()
            .collect(),
        AgentKind::Codex => {
            let mut files = Vec::new();
            collect_rollouts(&dir.join(".switchyard/sessions"), 0, &mut files);
            files.sort_by(|a, b| a.file_name().cmp(&b.file_name()));
            files
        }
    }
}

/// Reads the whole log once and cuts it into days of `days`. None when there is no log, it cannot
/// be read, or it still is what `ask.seen` says. `zone` names the calendar in the mark.
pub fn read(
    home: &Path,
    data_dir: &Path,
    ask: &UsageAsk,
    zone: &str,
    days: &dyn DayZone,
) -> Option<UsageRead> {
    let files = session_logs(home, data_dir, ask);
    if files.is_empty() {
        return None;
    }
    let mut mark = zone.to_string();
    for file in &files {
        let meta = std::fs::metadata(file).ok()?;
        mark.push_str(&format!(
            "|{}:{}:{:?}",
            file.display(),
            meta.len(),
            meta.modified().ok()
        ));
    }
    if ask.seen.as_ref() == Some(&mark) {
        return None;
    }
    let texts: std::io::Result<Vec<String>> = files.iter().map(std::fs::read_to_string).collect();
    let text = texts.ok()?.join("\n");
    // Core and Runner come from the same release, and so does the price list.
    let prices = PriceTable::builtin();
    let parsed = match ask.agent {
        AgentKind::Claude => parse_claude_days(&text, days, &prices),
        AgentKind::Codex => parse_codex_days(&text, days, &prices),
    };
    let days = parsed.into_iter().map(|(day, report)| {
        let mut usage = report.usage;
        usage.unpriced_models = report.unpriced_models;
        (day, (usage, report.models))
    });
    Some(UsageRead {
        id: ask.id.clone(),
        mark,
        days: days.collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use switchyard_usage::OffsetZone;

    #[test]
    fn totals_leave_the_computer_and_unchanged_logs_are_not_read_again() {
        let home = tempfile::tempdir().unwrap();
        let project = home.path().join(".claude/projects/p");
        std::fs::create_dir_all(&project).unwrap();
        let line = r#"{"type":"assistant","timestamp":"2026-01-02T03:04:05Z","requestId":"r","message":{"id":"m","model":"claude-opus-5-5","content":[{"type":"text","text":"a private word"}],"usage":{"input_tokens":7,"output_tokens":1}}}"#;
        std::fs::write(project.join("s-1.jsonl"), line).unwrap();
        let zone = OffsetZone::fixed(0);
        let mut ask = UsageAsk {
            id: "s-1".into(),
            agent: AgentKind::Claude,
            seen: None,
        };
        let look = |ask: &UsageAsk, zone_id| read(home.path(), home.path(), ask, zone_id, &zone);
        let found = look(&ask, "here").unwrap();
        let (_, (total, _)) = found.days.iter().next().unwrap();
        assert_eq!((found.days.len(), total.input_tokens), (1, 7));
        let sent = serde_json::to_string(&found).unwrap();
        assert!(!sent.contains("private word"), "{sent}");

        ask.seen = Some(found.mark);
        assert!(look(&ask, "here").is_none());
        assert!(look(&ask, "elsewhere").is_some(), "other days");
        ask = UsageAsk {
            id: "../p/s-1".into(),
            seen: None,
            ..ask
        };
        assert!(look(&ask, "here").is_none(), "not an id");
    }
}
