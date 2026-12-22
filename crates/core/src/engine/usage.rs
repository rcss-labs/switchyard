//! Token usage: ingest Claude transcripts, summarise per day.

use super::*;
use chrono::NaiveDate;
use std::path::PathBuf;
use switchyard_intake::usage::{
    parse_claude_transcript, parse_codex_session, usage_days, UsageReport,
};
use switchyard_proto::{SessionState, UsageSummary};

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

fn collect_rollouts(dir: &std::path::Path, depth: u8, out: &mut Vec<PathBuf>) {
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
    /// Local Claude sessions only. Codex usage is not ingested yet (its logs are not named by
    /// our session id, so they cannot be matched reliably).
    pub fn ingest_usage(&self) {
        let projects = self.cfg.home.join(".claude/projects");
        let today = self.now().date_naive();
        let days = [today, today.pred_opt().unwrap_or(today)];
        let Ok(sessions) = self.store.list_sessions() else {
            return;
        };
        for s in sessions {
            if s.agent == switchyard_proto::AgentKind::Codex
                && s.host == switchyard_proto::LOCAL_HOST
            {
                self.ingest_codex_usage(&s, days);
                continue;
            }
            if s.agent != switchyard_proto::AgentKind::Claude
                || s.host != switchyard_proto::LOCAL_HOST
                || s.state == SessionState::Preparing
            {
                continue;
            }
            let Some(path) = find_transcript(&projects, &s.id) else {
                continue;
            };
            let Ok(text) = std::fs::read_to_string(&path) else {
                continue;
            };
            self.ingest_days(&s, days, &text, parse_claude_transcript);
        }
    }

    /// Reads today and yesterday of one session's log; the first time, every older day it
    /// holds too (once per session, in the background tick). Then keeps the session's total
    /// up to date; observers hear when it changes.
    fn ingest_days(
        &self,
        s: &Session,
        days: [NaiveDate; 2],
        text: &str,
        parse: fn(&str, Option<NaiveDate>, &switchyard_intake::usage::PriceTable) -> UsageReport,
    ) {
        for day in days {
            self.record_day(&s.id, day, parse(text, Some(day), &self.prices), false);
        }
        if !self.store.usage_backfilled(&s.id).unwrap_or(true) {
            for day in usage_days(text).into_iter().filter(|d| !days.contains(d)) {
                self.record_day(&s.id, day, parse(text, Some(day), &self.prices), true);
            }
            let _ = self.store.mark_usage_backfilled(&s.id);
        }
        // The session carries its total over all days.
        if let Ok(total) = self.store.usage_for_session(&s.id) {
            if total != s.usage {
                let _ = self.update_session(&s.id, |x| {
                    x.usage = total.clone();
                    true
                });
            }
        }
    }

    /// Stores one day, in total and by model. A day read again later than it was first
    /// recorded (`only_if_more`) is replaced only if the log still holds at least what was
    /// recorded, so a log that was cut short never lowers an earlier figure.
    fn record_day(
        &self,
        session_id: &str,
        day: NaiveDate,
        report: UsageReport,
        only_if_more: bool,
    ) {
        let mut usage = report.usage;
        usage.unpriced_models = report.unpriced_models;
        if only_if_more {
            if let Ok(Some(had)) = self.store.usage_for_session_day(session_id, day) {
                let count = |u: &switchyard_proto::TokenUsage| {
                    u.input_tokens + u.output_tokens + u.cache_read_tokens + u.cache_write_tokens
                };
                if count(&usage) < count(&had) {
                    return;
                }
            }
        }
        let _ = self
            .store
            .set_usage_day(session_id, day, &usage, &report.models);
    }

    /// Codex keeps its rollout files in the session's private CODEX_HOME
    /// (`sessions/YYYY/MM/DD/rollout-*.jsonl`). After a resume there are several; read in order as
    /// one log so cumulative totals carry on rather than being added twice.
    fn ingest_codex_usage(&self, s: &Session, days: [NaiveDate; 2]) {
        let root = self
            .cfg
            .data_dir
            .join("sessions")
            .join(&s.id)
            .join(".switchyard/sessions");
        let mut files = Vec::new();
        collect_rollouts(&root, 0, &mut files);
        if files.is_empty() {
            return;
        }
        files.sort_by(|a, b| a.file_name().cmp(&b.file_name()));
        let text: String = files
            .iter()
            .filter_map(|f| std::fs::read_to_string(f).ok())
            .collect::<Vec<_>>()
            .join("\n");
        self.ingest_days(s, days, &text, parse_codex_session);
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
            None => self.now().date_naive(),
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
