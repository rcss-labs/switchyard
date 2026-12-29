//! The limits of the plan, as Codex writes them into its logs on this computer. Only figures
//! leave the computer, never what was said.

use crate::usage::{collect_rollouts, find_transcript, is_of, rollouts_of};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::SystemTime;
use switchyard_proto::AgentKind;
use switchyard_usage::{codex_rate_limits, codex_stopped_for_limit, CodexLimits};

/// Only this much of the end of a log is read.
const TAIL: u64 = 64 * 1024;
/// Only this much of the end of a Claude transcript is read for the time of its limit.
const TRANSCRIPT_TAIL: u64 = 256 * 1024;
/// The logs written last, besides those of the agents that are asked for.
const NEWEST: usize = 3;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LimitsRead {
    /// The newest figures of all the logs that were read.
    pub codex: Option<CodexLimits>,
    /// The agents whose last turn ended because of a limit, and when.
    pub stopped: Vec<(String, DateTime<Utc>)>,
}

fn tail(path: &Path, limit: u64) -> Option<String> {
    let mut file = std::fs::File::open(path).ok()?;
    let length = file.metadata().ok()?.len();
    file.seek(SeekFrom::Start(length.saturating_sub(limit)))
        .ok()?;
    let mut bytes = Vec::new();
    file.take(limit).read_to_end(&mut bytes).ok()?;
    // The first line may be a part of one: it does not parse and is passed over.
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

fn written(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).ok()?.modified().ok()
}

/// When a log of one of these conversations was last written. Nothing of it is read.
pub fn log_written(
    claude_home: &Path,
    codex_home: &Path,
    agent: AgentKind,
    conversations: &[String],
) -> Option<DateTime<Utc>> {
    let logs = conversations.iter().flat_map(|id| match agent {
        AgentKind::Claude => find_transcript(&claude_home.join("projects"), id)
            .into_iter()
            .collect(),
        AgentKind::Codex => rollouts_of(codex_home, id),
        AgentKind::Opencode => Vec::new(),
    });
    logs.filter_map(|path| written(&path)).max().map(Into::into)
}

/// `agents`: the session and Codex's id of its conversation.
pub fn read(codex_home: &Path, agents: &[(String, String)]) -> LimitsRead {
    let mut read = LimitsRead::default();
    let mut logs: Vec<PathBuf> = Vec::new();
    collect_rollouts(&codex_home.join("sessions"), 0, &mut logs);
    // The newest first; the tree is walked once, however many agents there are.
    logs.sort_by_cached_key(|path| std::cmp::Reverse(written(path)));
    let all = logs.clone();
    logs.truncate(NEWEST);
    for (session, conversation) in agents {
        let own = all.iter().find(|log| is_of(log, conversation));
        let Some(last) = own.cloned() else { continue };
        if let Some(at) = tail(&last, TAIL)
            .as_deref()
            .and_then(codex_stopped_for_limit)
        {
            read.stopped.push((session.clone(), at));
        }
        logs.push(last);
    }
    read.codex = logs
        .iter()
        .filter_map(|path| codex_rate_limits(&tail(path, TAIL)?))
        .max_by_key(|limits| limits.as_of);
    read
}

/// The time at which a Claude conversation's limit resets, when its last turn was stopped by a
/// limit. `None` unless the last assistant line of its transcript says `rate_limit`.
pub fn claude_reset(claude_home: &Path, conversation: &str) -> Option<DateTime<Utc>> {
    // The id names a file in the project folders: nothing with a separator may name one.
    let plain = conversation
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-');
    if !plain {
        return None;
    }
    let path = find_transcript(&claude_home.join("projects"), conversation)?;
    let text = tail(&path, TRANSCRIPT_TAIL)?;
    // A line cut by the start of the piece does not parse, and is passed over.
    let last = text
        .lines()
        .rev()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find(|line| line["type"] == "assistant")?;
    if last["error"] != "rate_limit" {
        return None;
    }
    DateTime::from_timestamp(last["quotaLimits"]["resetsAt"].as_i64()?, 0)
}

#[cfg(test)]
mod claude_reset_tests {
    use super::*;

    /// A Claude home whose project folder holds the transcript of `conversation`.
    fn home_with(conversation: &str, text: &str) -> tempfile::TempDir {
        let home = tempfile::tempdir().unwrap();
        let project = home.path().join("projects/p");
        std::fs::create_dir_all(&project).unwrap();
        std::fs::write(project.join(format!("{conversation}.jsonl")), text).unwrap();
        home
    }

    const USER_LINE: &str = r#"{"type":"user","message":{"content":"go"}}"#;
    const LIMIT_LINE: &str = r#"{"type":"assistant","error":"rate_limit","quotaLimits":{"rateLimitType":"five_hour","resetsAt":1798492800}}"#;
    const ANSWER_LINE: &str =
        r#"{"type":"assistant","message":{"content":[{"type":"text","text":"done"}]}}"#;

    #[test]
    fn the_reset_is_read_from_the_log() {
        let home = home_with("c-1", &format!("{USER_LINE}\n{LIMIT_LINE}\n"));
        assert_eq!(
            claude_reset(home.path(), "c-1"),
            DateTime::from_timestamp(1798492800, 0)
        );
        // A conversation id is a name, never a path into the folders of other transcripts.
        assert_eq!(claude_reset(home.path(), "../p/c-1"), None);
    }

    #[test]
    fn an_older_stop_in_the_log_is_not_taken() {
        let home = home_with("c-1", &format!("{LIMIT_LINE}\n{ANSWER_LINE}\n"));
        assert_eq!(claude_reset(home.path(), "c-1"), None);
    }

    #[test]
    fn a_line_cut_by_the_start_of_the_piece_is_passed_over() {
        // The limit line is longer than the piece read, so only its end is in the window.
        let padding = "x".repeat(TRANSCRIPT_TAIL as usize + 1024);
        let cut = format!(
            r#"{{"type":"assistant","error":"rate_limit","quotaLimits":{{"resetsAt":1798492800}},"pad":"{padding}"}}"#
        );
        let home = home_with("c-1", &format!("{cut}\n{USER_LINE}\n"));
        assert_eq!(claude_reset(home.path(), "c-1"), None);
    }
}
