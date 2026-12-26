//! The limits of the plan, as Codex writes them into its logs on this computer. Only figures
//! leave the computer, never what was said.

use crate::usage::{collect_rollouts, find_transcript, is_of, rollouts_of};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::SystemTime;
use switchyard_proto::AgentKind;
use switchyard_usage::{codex_rate_limits, codex_stopped_for_limit, CodexLimits};

/// Only this much of the end of a log is read.
const TAIL: u64 = 64 * 1024;
/// The logs written last, besides those of the agents that are asked for.
const NEWEST: usize = 3;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LimitsRead {
    /// The newest figures of all the logs that were read.
    pub codex: Option<CodexLimits>,
    /// The agents whose last turn ended because of a limit, and when.
    pub stopped: Vec<(String, DateTime<Utc>)>,
}

fn tail(path: &Path) -> Option<String> {
    let mut file = std::fs::File::open(path).ok()?;
    let length = file.metadata().ok()?.len();
    file.seek(SeekFrom::Start(length.saturating_sub(TAIL)))
        .ok()?;
    let mut bytes = Vec::new();
    file.take(TAIL).read_to_end(&mut bytes).ok()?;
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
        if let Some(at) = tail(&last).as_deref().and_then(codex_stopped_for_limit) {
            read.stopped.push((session.clone(), at));
        }
        logs.push(last);
    }
    read.codex = logs
        .iter()
        .filter_map(|path| codex_rate_limits(&tail(path)?))
        .max_by_key(|limits| limits.as_of);
    read
}
