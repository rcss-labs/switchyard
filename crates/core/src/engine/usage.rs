//! Token usage: ingest Claude transcripts, summarise per day.

use super::*;
use chrono::NaiveDate;
use switchyard_intake::usage::{DayTable, DayZone, LocalZone};
use switchyard_proto::{SessionState, UsageSummary, LOCAL_HOST};
use switchyard_runner::usage::{UsageAsk, UsageRead};

/// The calendar days are cut in, and what each session's logs looked like when they were last read.
pub(crate) struct IngestState {
    zone: std::sync::Mutex<Arc<dyn DayZone>>,
    seen: std::sync::Mutex<HashMap<String, String>>,
    /// Sessions of other hosts that were read after they were over: which end that was, and in
    /// which zone. One that was started again and has ended since is asked for again.
    settled: std::sync::Mutex<HashMap<String, String>>,
}

impl Default for IngestState {
    fn default() -> Self {
        Self {
            zone: std::sync::Mutex::new(Arc::new(LocalZone)),
            seen: Default::default(),
            settled: Default::default(),
        }
    }
}

fn end_of(s: &Session, zone: &str) -> String {
    format!("{:?} {zone}", s.ended_at)
}

pub(super) async fn usage_loop(engine: Arc<Engine>) {
    let mut ticker = tokio::time::interval(engine.cfg.usage_interval);
    // One question at a time for each host: a slow one keeps nobody waiting.
    let mut asked: HashMap<String, tokio::task::JoinHandle<()>> = HashMap::new();
    loop {
        ticker.tick().await;
        let hosts = engine.links().map(|l| l.hosts()).unwrap_or_default();
        asked.retain(|_, asking| !asking.is_finished());
        for host in hosts.into_iter().map(|h| h.name) {
            if !engine.host_connected(&host) || asked.contains_key(&host) {
                continue;
            }
            let (engine, name) = (engine.clone(), host.clone());
            let asking = tokio::spawn(async move {
                if let Err(e) = engine.ingest_host_usage(&name).await {
                    tracing::debug!(host = %name, "usage not read: {e}");
                }
            });
            asked.insert(host, asking);
        }
        let e = engine.clone();
        let _ = tokio::task::spawn_blocking(move || {
            e.note_alive();
            e.ingest_usage();
            e.note_alive();
        })
        .await;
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

    /// Reads the agents' logs of this computer's sessions. A session whose logs have not changed
    /// since the last read here (and whose time zone is the same) costs nothing.
    pub fn ingest_usage(&self) {
        let Ok(sessions) = self.store.list_sessions() else {
            return;
        };
        for s in sessions {
            if s.host == LOCAL_HOST {
                self.ingest_session_usage(&s);
            }
        }
    }

    fn ask_for(&self, s: &Session) -> UsageAsk {
        UsageAsk {
            id: s.id.clone(),
            agent: s.agent,
            conversations: s
                .earlier_conversations
                .iter()
                .chain(&s.conversation_id)
                .cloned()
                .collect(),
            seen: self.usage_ingest.seen.lock().unwrap().get(&s.id).cloned(),
        }
    }

    pub(crate) fn ingest_session_usage(&self, s: &Session) {
        if s.state == SessionState::Preparing {
            return;
        }
        let zone = self.zone();
        let (home, data) = (&self.cfg.home, &self.cfg.data_dir);
        let claude_home = self.cfg.programs.claude_home(home);
        let codex_home = self.cfg.programs.codex_home(home);
        let ask = self.ask_for(s);
        let read = switchyard_runner::usage::read(
            &claude_home,
            &codex_home,
            data,
            &ask,
            &zone.id(),
            &*zone,
        );
        if let Some(read) = read {
            self.record_usage(s, read);
        }
    }

    /// The same for the sessions of another host, whose Runner reads the logs there and sends
    /// totals. One question for all of them, without those that are over and were read since.
    pub(crate) async fn ingest_host_usage(&self, host: &str) -> Result<(), String> {
        let zone = self.zone().id();
        let mut sessions = self.store.list_sessions().map_err(|e| e.to_string())?;
        {
            let settled = self.usage_ingest.settled.lock().unwrap();
            sessions.retain(|s| {
                s.host == host
                    && s.state != SessionState::Preparing
                    && !(super::is_over(s.state) && settled.get(&s.id) == Some(&end_of(s, &zone)))
            });
        }
        self.ingest_usage_of(host, sessions).await
    }

    /// Every session must be of `host`.
    pub(crate) async fn ingest_usage_of(
        &self,
        host: &str,
        sessions: Vec<Session>,
    ) -> Result<(), String> {
        let Some(first) = sessions.iter().map(|s| s.created_at).min() else {
            return Ok(());
        };
        let zone = self.zone();
        let day = chrono::Duration::days(1);
        let days = DayTable::of(
            &*zone,
            zone.day_of(first - day),
            zone.day_of(self.now() + day),
        );
        let asks = sessions.iter().map(|s| self.ask_for(s)).collect();
        let ws = self.workspace(host).map_err(|e| e.message)?;
        let read = ws.usage(asks, zone.id(), days).await.map_err(|e| e.0)?;
        let engine = self.arc();
        tokio::task::spawn_blocking(move || {
            let mut read: HashMap<String, UsageRead> =
                read.into_iter().map(|r| (r.id.clone(), r)).collect();
            for s in &sessions {
                if let Some(read) = read.remove(&s.id) {
                    engine.record_usage(s, read);
                }
                let mut settled = engine.usage_ingest.settled.lock().unwrap();
                if super::is_over(s.state) {
                    settled.insert(s.id.clone(), end_of(s, &zone.id()));
                } else {
                    settled.remove(&s.id);
                }
            }
        })
        .await
        .map_err(|e| e.to_string())
    }

    /// Replaces ALL the session's usage rows in one step, so a session never has days cut in two
    /// ways. Nothing is replaced when the log holds less than what is recorded (a shortened log).
    fn record_usage(&self, s: &Session, read: UsageRead) {
        let tokens = |u: &switchyard_proto::TokenUsage| {
            u.input_tokens + u.output_tokens + u.cache_read_tokens + u.cache_write_tokens
        };
        let found: u64 = read.days.values().map(|(u, _)| tokens(u)).sum();
        let recorded = self
            .store
            .usage_for_session(&s.id)
            .map(|u| tokens(&u))
            .unwrap_or(u64::MAX);
        if found >= recorded && self.store.replace_session_usage(&s.id, &read.days).is_err() {
            return;
        }
        let mut seen = self.usage_ingest.seen.lock().unwrap();
        seen.insert(s.id.clone(), read.mark);
        drop(seen);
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
