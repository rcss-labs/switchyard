//! Token usage: ingest Claude transcripts, summarise per day.

use super::*;
use chrono::NaiveDate;
use std::path::PathBuf;
use switchyard_intake::usage::{parse_claude_days, parse_codex_days, DayZone, LocalZone};
use switchyard_proto::{SessionState, UsageSummary};

/// The calendar days are cut in, and what each session's logs looked like when they were last read.
pub(crate) struct IngestState {
    zone: std::sync::Mutex<Arc<dyn DayZone>>,
    seen: std::sync::Mutex<std::collections::HashMap<String, String>>,
}

impl Default for IngestState {
    fn default() -> Self {
        Self {
            zone: std::sync::Mutex::new(Arc::new(LocalZone)),
            seen: Default::default(),
        }
    }
}

pub(super) async fn usage_loop(engine: Arc<Engine>) {
    let mut ticker = tokio::time::interval(engine.cfg.usage_interval);
    loop {
        ticker.tick().await;
        let e = engine.clone();
        let _ = tokio::task::spawn_blocking(move || {
            e.note_alive();
            e.ingest_usage();
            e.note_alive();
        })
        .await;
    }
}

/// `<projects>/<project-dir>/<session-id>.jsonl`; Claude names the file after `--session-id`.
fn find_transcript(projects: &std::path::Path, session_id: &str) -> Option<PathBuf> {
    let file = format!("{session_id}.jsonl");
    std::fs::read_dir(projects)
        .ok()?
        .flatten()
        .map(|d| d.path().join(&file))
        .find(|p| p.is_file())
}

pub(crate) fn collect_rollouts(dir: &std::path::Path, depth: u8, out: &mut Vec<PathBuf>) {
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

impl Engine {
    /// The time zone usage days, summaries and history periods are cut in.
    pub(crate) fn zone(&self) -> Arc<dyn DayZone> {
        self.usage_ingest.zone.lock().unwrap().clone()
    }

    /// Replaces the time zone (tests; Core itself uses the computer's local one).
    pub fn set_usage_zone(&self, zone: Arc<dyn DayZone>) {
        *self.usage_ingest.zone.lock().unwrap() = zone;
    }

    /// Reads the agents' logs of local sessions. A session whose logs have not changed since the
    /// last read here (and whose time zone is the same) costs nothing.
    pub fn ingest_usage(&self) {
        let Ok(sessions) = self.store.list_sessions() else {
            return;
        };
        for s in sessions {
            if s.host == switchyard_proto::LOCAL_HOST {
                self.ingest_session_usage(&s);
            }
        }
    }

    /// Claude: the transcript named after the session. Codex: the rollout files in the
    /// session's private CODEX_HOME (`sessions/YYYY/MM/DD/rollout-*.jsonl`); after a resume there
    /// are several, read in order as one log so cumulative totals carry on.
    fn session_logs(&self, s: &Session) -> Vec<PathBuf> {
        match s.agent {
            switchyard_proto::AgentKind::Claude if s.state != SessionState::Preparing => {
                find_transcript(&self.cfg.home.join(".claude/projects"), &s.id)
                    .into_iter()
                    .collect()
            }
            switchyard_proto::AgentKind::Codex => {
                let root = self
                    .cfg
                    .data_dir
                    .join("sessions")
                    .join(&s.id)
                    .join(".switchyard/sessions");
                let mut files = Vec::new();
                collect_rollouts(&root, 0, &mut files);
                files.sort_by(|a, b| a.file_name().cmp(&b.file_name()));
                files
            }
            _ => Vec::new(),
        }
    }

    /// Reads the whole log once, cuts it into local days and replaces ALL the session's usage
    /// rows in one step, so a session never has days cut in two ways. Nothing is replaced when
    /// the log is gone or holds less than what is recorded (a shortened log).
    pub(crate) fn ingest_session_usage(&self, s: &Session) {
        let files = self.session_logs(s);
        if files.is_empty() {
            return;
        }
        let zone = self.zone();
        let mut fingerprint = zone.id();
        for file in &files {
            let Ok(meta) = std::fs::metadata(file) else {
                return;
            };
            fingerprint.push_str(&format!(
                "|{}:{}:{:?}",
                file.display(),
                meta.len(),
                meta.modified().ok()
            ));
        }
        if self.usage_ingest.seen.lock().unwrap().get(&s.id) == Some(&fingerprint) {
            return;
        }
        let texts: Option<Vec<String>> = files
            .iter()
            .map(|f| std::fs::read_to_string(f).ok())
            .collect();
        let Some(texts) = texts else {
            return;
        };
        let text = texts.join("\n");
        let parsed = match s.agent {
            switchyard_proto::AgentKind::Claude => parse_claude_days(&text, &*zone, &self.prices),
            switchyard_proto::AgentKind::Codex => parse_codex_days(&text, &*zone, &self.prices),
        };
        let days: switchyard_store::UsageDays = parsed
            .into_iter()
            .map(|(day, report)| {
                let mut usage = report.usage;
                usage.unpriced_models = report.unpriced_models;
                (day, (usage, report.models))
            })
            .collect();
        let tokens = |u: &switchyard_proto::TokenUsage| {
            u.input_tokens + u.output_tokens + u.cache_read_tokens + u.cache_write_tokens
        };
        let found: u64 = days.values().map(|(u, _)| tokens(u)).sum();
        let recorded = self
            .store
            .usage_for_session(&s.id)
            .map(|u| tokens(&u))
            .unwrap_or(u64::MAX);
        if found >= recorded && self.store.replace_session_usage(&s.id, &days).is_err() {
            return;
        }
        self.usage_ingest
            .seen
            .lock()
            .unwrap()
            .insert(s.id.clone(), fingerprint);
        // The session carries its total over all days; observers hear when it changes.
        if let Ok(total) = self.store.usage_for_session(&s.id) {
            if total != s.usage {
                let _ = self.update_session(&s.id, |x| {
                    x.usage = total.clone();
                    true
                });
            }
        }
    }

    /// Tells the store Core is running, so time while it is stopped is not counted as work.
    pub(crate) fn note_alive(&self) {
        let silence = chrono::Duration::from_std(self.cfg.usage_interval * 3)
            .unwrap_or_else(|_| chrono::Duration::seconds(180))
            .max(chrono::Duration::seconds(150));
        let _ = self.store.note_core_alive(self.now(), silence);
    }

    pub(crate) fn usage_summary(&self, day: Option<&str>) -> ApiResult {
        let day = match day {
            Some(d) => NaiveDate::parse_from_str(d, "%Y-%m-%d")
                .map_err(|_| invalid("day must be YYYY-MM-DD"))?,
            None => self.zone().day_of(self.now()),
        };
        let total = self.store.usage_for_day(day).map_err(store_err)?;
        let by_session = self
            .store
            .usage_by_session_for_day(day)
            .map_err(store_err)?;
        let unpriced_models = total.unpriced_models.clone();
        to_value(&UsageSummary {
            total,
            by_session,
            unpriced_models,
        })
    }
}
