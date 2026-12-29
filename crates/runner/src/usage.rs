//! The CLIs' own logs of a session: token totals per day, and whether a conversation exists. They
//! are read on the computer that has them; only totals leave it, never what was said.

use crate::ops::session_dir;
use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use switchyard_proto::{AgentKind, TokenUsage};
use switchyard_usage::{parse_claude_days, parse_codex_conversations, DayZone, PriceTable};

/// Per day: the total and the figures by model.
pub type DayTotals = BTreeMap<NaiveDate, (TokenUsage, BTreeMap<String, TokenUsage>)>;

/// A session whose usage is asked for.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UsageAsk {
    pub id: String,
    pub agent: AgentKind,
    /// The CLI's own ids of the conversations, which their logs are named by.
    pub conversations: Vec<String>,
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

/// Codex's logs of one conversation below a `CODEX_HOME`. A resume names the file.
pub fn rollouts_of(codex_home: &Path, conversation: &str) -> Vec<PathBuf> {
    let mut files = Vec::new();
    collect_rollouts(&codex_home.join("sessions"), 0, &mut files);
    files.retain(|file| is_of(file, conversation));
    files
}

pub(crate) fn is_of(rollout: &Path, conversation: &str) -> bool {
    let ending = format!("-{conversation}.jsonl");
    let name = rollout.file_name().and_then(|n| n.to_str());
    name.is_some_and(|n| n.ends_with(&ending))
}

/// `<projects>/<project-dir>/<session-id>.jsonl`; Claude names the file after `--session-id`.
pub(crate) fn find_transcript(projects: &Path, session_id: &str) -> Option<PathBuf> {
    let file = format!("{session_id}.jsonl");
    std::fs::read_dir(projects)
        .ok()?
        .flatten()
        .map(|d| d.path().join(&file))
        .find(|p| p.is_file())
}

/// Claude: the transcripts of the conversations, and the one named after the session. Codex: the
/// rollout files of the conversations in the owner's `CODEX_HOME`, and all that an earlier version
/// kept in a `CODEX_HOME` of the session's own. Those of one conversation are read in order as one
/// log, so its cumulative totals carry on.
fn session_logs(
    claude_home: &Path,
    codex_home: &Path,
    data_dir: &Path,
    ask: &UsageAsk,
) -> Vec<PathBuf> {
    // a plain id, or no file at all
    let Some(dir) = session_dir(data_dir, &ask.id) else {
        return Vec::new();
    };
    match ask.agent {
        AgentKind::Claude => {
            // An older record names no conversation: its one has the session's id.
            let ids: BTreeSet<&String> = ask.conversations.iter().chain([&ask.id]).collect();
            let projects = claude_home.join("projects");
            ids.into_iter()
                .filter_map(|id| find_transcript(&projects, id))
                .collect()
        }
        AgentKind::Codex => {
            let mut files = Vec::new();
            collect_rollouts(&dir.join(".switchyard/sessions"), 0, &mut files);
            for conversation in &ask.conversations {
                files.extend(rollouts_of(codex_home, conversation));
            }
            files.sort_by(|a, b| a.file_name().cmp(&b.file_name()));
            files.dedup();
            files
        }
        // It tells its usage itself: there is no log to read.
        AgentKind::Opencode => Vec::new(),
    }
}

/// Reads the whole log once and cuts it into days of `days`. None when there is no log, it cannot
/// be read, or it still is what `ask.seen` says. `zone` names the calendar in the mark.
pub fn read(
    claude_home: &Path,
    codex_home: &Path,
    data_dir: &Path,
    ask: &UsageAsk,
    zone: &str,
    days: &dyn DayZone,
) -> Option<UsageRead> {
    let files = session_logs(claude_home, codex_home, data_dir, ask);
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
    // By conversation, each in the order of its files. A file of an earlier version's own home
    // that names none of them carries on the first.
    let mut texts: BTreeMap<Option<&String>, String> = BTreeMap::new();
    for file in &files {
        let own = ask.conversations.iter().find(|id| is_of(file, id));
        let key = own.or(ask.conversations.first());
        let text = texts.entry(key).or_default();
        text.push_str(&std::fs::read_to_string(file).ok()?);
        text.push('\n');
    }
    let texts: Vec<String> = texts.into_values().collect();
    // Core and Runner come from the same release, and so does the price list.
    let prices = PriceTable::builtin();
    let parsed = match ask.agent {
        AgentKind::Claude => parse_claude_days(&texts.concat(), days, &prices),
        AgentKind::Codex => parse_codex_conversations(&texts, days, &prices),
        AgentKind::Opencode => return None,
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
        let project = home.path().join("projects/p");
        std::fs::create_dir_all(&project).unwrap();
        let line = r#"{"type":"assistant","timestamp":"2026-01-02T03:04:05Z","requestId":"r","message":{"id":"m","model":"claude-opus-5-5","content":[{"type":"text","text":"a private word"}],"usage":{"input_tokens":7,"output_tokens":1}}}"#;
        std::fs::write(project.join("s-1.jsonl"), line).unwrap();
        let zone = OffsetZone::fixed(0);
        let mut ask = UsageAsk {
            id: "s-1".into(),
            agent: AgentKind::Claude,
            conversations: Vec::new(),
            seen: None,
        };
        let look = |ask: &UsageAsk, zone_id| {
            read(home.path(), home.path(), home.path(), ask, zone_id, &zone)
        };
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

    #[test]
    fn codex_logs_are_found_in_the_owners_home_and_in_an_old_one_of_the_session() {
        let dir = tempfile::tempdir().unwrap();
        let (codex, data) = (dir.path().join("codex"), dir.path().join("data"));
        let day = codex.join("sessions/2026/01/02");
        let old = data.join("sessions/s-1/.switchyard/sessions/2026/01/01");
        for (folder, name) in [
            (&day, "rollout-2026-01-02T00-00-00-mine.jsonl"),
            (&day, "rollout-2026-01-02T00-00-01-other.jsonl"),
            (&old, "rollout-2026-01-01T00-00-00-before.jsonl"),
        ] {
            std::fs::create_dir_all(folder).unwrap();
            std::fs::write(folder.join(name), "").unwrap();
        }
        let mut ask = UsageAsk {
            id: "s-1".into(),
            agent: AgentKind::Codex,
            conversations: vec!["mine".into()],
            seen: None,
        };
        let logs = |ask: &UsageAsk| session_logs(dir.path(), &codex, &data, ask);
        assert_eq!(
            logs(&ask),
            [
                old.join("rollout-2026-01-01T00-00-00-before.jsonl"),
                day.join("rollout-2026-01-02T00-00-00-mine.jsonl")
            ]
        );
        ask.conversations.clear();
        assert_eq!(logs(&ask).len(), 1);
    }

    #[test]
    fn a_second_codex_conversation_is_counted_from_zero() {
        let dir = tempfile::tempdir().unwrap();
        let day = dir.path().join("codex/sessions/2026/01/02");
        std::fs::create_dir_all(&day).unwrap();
        let count = |total: u64| {
            format!(
                r#"{{"type":"event_msg","timestamp":"2026-01-02T03:04:05Z","payload":{{"type":"token_count","info":{{"total_token_usage":{{"input_tokens":{total}}}}}}}}}"#
            )
        };
        // the first conversation was resumed into a second file, then a second one was begun
        for (name, total) in [
            ("rollout-2026-01-02T00-00-00-first.jsonl", 10_000),
            ("rollout-2026-01-02T00-00-01-first.jsonl", 12_000),
            ("rollout-2026-01-02T00-00-02-second.jsonl", 8_000),
        ] {
            std::fs::write(day.join(name), count(total)).unwrap();
        }
        let ask = UsageAsk {
            id: "s-1".into(),
            agent: AgentKind::Codex,
            conversations: vec!["first".into(), "second".into()],
            seen: None,
        };
        let zone = OffsetZone::fixed(0);
        let codex = dir.path().join("codex");
        let found = read(dir.path(), &codex, dir.path(), &ask, "here", &zone).unwrap();
        let (_, (total, _)) = found.days.iter().next().unwrap();
        assert_eq!(total.input_tokens, 20_000);
    }

    #[test]
    fn usage_of_both_conversations_counts() {
        let home = tempfile::tempdir().unwrap();
        let project = home.path().join("projects/p");
        std::fs::create_dir_all(&project).unwrap();
        for (conversation, id, input) in [("s-1", "a", 7), ("second", "b", 5)] {
            let line = format!(
                r#"{{"type":"assistant","timestamp":"2026-01-02T03:04:05Z","requestId":"{id}","message":{{"id":"{id}","model":"claude-opus-5-5","usage":{{"input_tokens":{input},"output_tokens":1}}}}}}"#
            );
            std::fs::write(project.join(format!("{conversation}.jsonl")), line).unwrap();
        }
        let zone = OffsetZone::fixed(0);
        // a record from before knows no ids; one of today names the first one too
        for conversations in [vec!["second"], vec!["s-1", "second"]] {
            let ask = UsageAsk {
                id: "s-1".into(),
                agent: AgentKind::Claude,
                conversations: conversations.into_iter().map(String::from).collect(),
                seen: None,
            };
            let found = read(home.path(), home.path(), home.path(), &ask, "here", &zone).unwrap();
            let (_, (total, _)) = found.days.iter().next().unwrap();
            assert_eq!(total.input_tokens, 12);
        }
    }

    #[test]
    fn a_conversation_named_twice_is_counted_once() {
        let dir = tempfile::tempdir().unwrap();
        let day = dir.path().join("codex/sessions/2026/01/02");
        std::fs::create_dir_all(&day).unwrap();
        let count = |total: u64| {
            format!(
                r#"{{"type":"event_msg","timestamp":"2026-01-02T03:04:05Z","payload":{{"type":"token_count","info":{{"total_token_usage":{{"input_tokens":{total}}}}}}}}}"#
            )
        };
        let text = format!("{}\n{}\n", count(100), count(200));
        std::fs::write(day.join("rollout-2026-01-02T00-00-00-mine.jsonl"), text).unwrap();
        let ask = UsageAsk {
            id: "s-1".into(),
            agent: AgentKind::Codex,
            conversations: vec!["mine".into(), "mine".into()],
            seen: None,
        };
        let zone = OffsetZone::fixed(0);
        let codex = dir.path().join("codex");
        let found = read(dir.path(), &codex, dir.path(), &ask, "here", &zone).unwrap();
        let (_, (total, _)) = found.days.iter().next().unwrap();
        assert_eq!(total.input_tokens, 200);
    }

    /// Real forks of Codex 0.163.0, shortened: with a history base, and with a copy of the parent.
    #[test]
    fn a_fork_and_its_parent_count_each_turn_once() {
        macro_rules! fixture {
            ($path:literal) => {
                (
                    $path,
                    include_str!(concat!("../../conversation/tests/fixtures/", $path)),
                )
            };
        }
        let forks = [
            [
                fixture!("codex-fork/rollout-2026-12-29T03-24-39-01a2bf66-424b-7490-8b4d-c630d89575f8.jsonl"),
                fixture!("codex-fork/rollout-2026-12-29T03-26-24-01a2bf67-da56-7380-bef8-964ea34fcaad.jsonl"),
            ],
            [
                fixture!("codex-legacy-fork/rollout-2026-12-29T04-00-17-01a2bf86-e04b-7dd1-a361-be63bff3ce45.jsonl"),
                fixture!("codex-legacy-fork/rollout-2026-12-29T04-00-33-01a2bf87-1edb-78a2-aa11-da6b20121d83.jsonl"),
            ],
        ];
        for logs in forks {
            let dir = tempfile::tempdir().unwrap();
            let day = dir.path().join("codex/sessions/2026/12/29");
            std::fs::create_dir_all(&day).unwrap();
            let mut conversations = Vec::new();
            for (path, text) in logs {
                let name = path.split('/').next_back().unwrap();
                std::fs::write(day.join(name), text).unwrap();
                let id = name.trim_end_matches(".jsonl");
                conversations.push(id[id.len() - 36..].to_string());
            }
            let ask = UsageAsk {
                id: "s-1".into(),
                agent: AgentKind::Codex,
                conversations,
                seen: None,
            };
            let zone = OffsetZone::fixed(0);
            let codex = dir.path().join("codex");
            let found = read(dir.path(), &codex, dir.path(), &ask, "here", &zone).unwrap();
            let (_, (total, _)) = found.days.iter().next().unwrap();
            assert_eq!(total.input_tokens, 3, "{}", logs[0].0);
        }
    }
}
