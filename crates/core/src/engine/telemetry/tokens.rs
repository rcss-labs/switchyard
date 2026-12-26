//! Tokens and cost: the growth of the store's totals, and `<data>/telemetry.json`, which keeps
//! the installation's id and what was counted.

// The tokens' and the sender's tasks remove this.
#![allow(dead_code)]

use super::TokenRow;
use chrono::{DateTime, TimeDelta, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use switchyard_proto::{AgentKind, TokenUsage};
use switchyard_store::UsageOfModel;

const FILE: &str = "telemetry.json";

/// What one agent had used of one model at the last look.
#[derive(Clone, Copy, Serialize, Deserialize)]
struct Seen {
    input: u64,
    output: u64,
    cache_read: u64,
    cache_write: u64,
    /// None: the store's figure was no number.
    cost_usd: Option<f64>,
}

impl Seen {
    fn of(usage: &TokenUsage) -> Seen {
        Seen {
            input: usage.input_tokens,
            output: usage.output_tokens,
            cache_read: usage.cache_read_tokens,
            cache_write: usage.cache_write_tokens,
            cost_usd: Some(usage.estimated_cost_usd).filter(|cost| cost.is_finite()),
        }
    }
}

/// By session id, then by model.
type Looked = BTreeMap<String, BTreeMap<String, Seen>>;

/// `telemetry.json`.
#[derive(Serialize, Deserialize)]
struct Stored {
    id: Option<String>,
    /// None: nothing was looked at since telemetry was switched on.
    counted: Option<Looked>,
}

fn read(path: &Path) -> Option<Stored> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

/// A clone counts apart from its source, for the preview: do not save it.
#[derive(Clone, Default)]
pub(crate) struct Counted {
    path: Option<PathBuf>,
    id: Option<String>,
    /// None: the next look is the first, and counts nothing.
    seen: Option<Looked>,
    /// The time of the last look of this run.
    looked_at: Option<DateTime<Utc>>,
    /// The running totals.
    rows: BTreeMap<(AgentKind, String), TokenRow>,
}

impl Counted {
    /// A file that is missing or cannot be read counts as a first look.
    pub(crate) fn load(data_dir: &Path) -> Counted {
        let path = data_dir.join(FILE);
        let stored = read(&path);
        let (id, seen) = stored.map_or((None, None), |s| (s.id, s.counted));
        Counted {
            path: Some(path),
            id,
            seen,
            ..Default::default()
        }
    }

    /// Random, made once.
    pub(crate) fn installation_id(&mut self) -> String {
        self.id
            .get_or_insert_with(|| uuid::Uuid::new_v4().to_string())
            .clone()
    }

    /// Adds the growth since the last look to the running totals and gives them. `kinds` says
    /// the tool of each session. A row's `since` is the time of the look before its first
    /// growth, or one second before `now` at the first growth after a start of Core.
    ///
    /// `now_totals` has to be the whole of the store: an agent that is not in it is forgotten,
    /// and counts whole if it comes back.
    pub(crate) fn grow(
        &mut self,
        now_totals: &[UsageOfModel],
        kinds: &HashMap<String, AgentKind>,
        now: DateTime<Utc>,
    ) -> Vec<TokenRow> {
        let since = self.looked_at.unwrap_or(now - TimeDelta::seconds(1));
        let first_look = self.seen.is_none();
        let before = self.seen.take().unwrap_or_default();
        let mut seen = Looked::new();
        for total in now_totals {
            let Some(&agent) = kinds.get(&total.session_id) else {
                continue;
            };
            let mut new = Seen::of(&total.usage);
            let old = before
                .get(&total.session_id)
                .and_then(|models| models.get(&total.model));
            if !first_look {
                self.add(agent, &total.model, old, &new, since);
            }
            // A cost that is no number leaves the last one that was.
            new.cost_usd = new.cost_usd.or(old.and_then(|old| old.cost_usd));
            seen.entry(total.session_id.clone())
                .or_default()
                .insert(total.model.clone(), new);
        }
        self.seen = Some(seen);
        self.looked_at = Some(now);
        self.rows.values().cloned().collect()
    }

    /// `old` is None for an agent and model not seen before: all of it is growth.
    fn add(
        &mut self,
        agent: AgentKind,
        model: &str,
        old: Option<&Seen>,
        new: &Seen,
        since: DateTime<Utc>,
    ) {
        let grown = |of: fn(&Seen) -> u64| of(new).saturating_sub(old.map_or(0, of));
        let input = grown(|s| s.input);
        let output = grown(|s| s.output);
        let cache_read = grown(|s| s.cache_read);
        let cache_write = grown(|s| s.cache_write);
        let cost = match (old, new.cost_usd) {
            (None, Some(new)) => new.max(0.0),
            (Some(old), Some(new)) => old.cost_usd.map_or(0.0, |old| (new - old).max(0.0)),
            (_, None) => 0.0,
        };
        if [input, output, cache_read, cache_write] == [0; 4] && cost == 0.0 {
            return;
        }
        let row = self
            .rows
            .entry((agent, model.to_owned()))
            .or_insert_with(|| TokenRow {
                since,
                agent,
                model: model.to_owned(),
                input: 0,
                output: 0,
                cache_read: 0,
                cache_write: 0,
                cost_usd: 0.0,
            });
        row.input = row.input.saturating_add(input);
        row.output = row.output.saturating_add(output);
        row.cache_read = row.cache_read.saturating_add(cache_read);
        row.cache_write = row.cache_write.saturating_add(cache_write);
        row.cost_usd += cost;
    }

    /// For when telemetry is switched off, or is found off at a start: drops what was counted, so
    /// that the next look is a first one again and nothing of the time off is counted. The
    /// installation's id and the running totals stay. A file that holds counted totals is
    /// written without them; no file is made. Calling it again is cheap and retries a write
    /// that failed.
    pub(crate) fn forget(&mut self) -> io::Result<()> {
        self.seen = None;
        self.looked_at = None;
        match self.path.as_deref().and_then(read) {
            Some(Stored {
                counted: Some(_), ..
            }) => self.save(),
            _ => Ok(()),
        }
    }

    /// Only the sender calls this, and only while the switch is on ([`Counted::forget`] writes
    /// once when it goes off).
    pub(crate) fn save(&self) -> io::Result<()> {
        let Some(path) = &self.path else {
            return Err(io::Error::new(io::ErrorKind::NotFound, "no data folder"));
        };
        let text = serde_json::to_vec(&Stored {
            id: self.id.clone(),
            counted: self.seen.clone(),
        })?;
        let new = path.with_extension("json.new");
        // One left by a crash would keep its own mode.
        match std::fs::remove_file(&new) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&new)?;
        file.write_all(&text)?;
        file.sync_all()?;
        std::fs::rename(&new, path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn at(second: u32) -> DateTime<Utc> {
        format!("2026-12-26T10:00:{second:02}Z").parse().unwrap()
    }

    fn used(session: &str, model: &str, tokens: u64, cost: f64) -> UsageOfModel {
        UsageOfModel {
            session_id: session.into(),
            model: model.into(),
            usage: TokenUsage {
                input_tokens: tokens,
                output_tokens: tokens * 2,
                cache_read_tokens: tokens * 3,
                cache_write_tokens: tokens * 4,
                estimated_cost_usd: cost,
                unpriced_models: Vec::new(),
            },
        }
    }

    fn row(since: u32, agent: AgentKind, model: &str, tokens: u64, cost: f64) -> TokenRow {
        TokenRow {
            since: at(since),
            agent,
            model: model.into(),
            input: tokens,
            output: tokens * 2,
            cache_read: tokens * 3,
            cache_write: tokens * 4,
            cost_usd: cost,
        }
    }

    fn kinds() -> HashMap<String, AgentKind> {
        [
            ("s1", AgentKind::Claude),
            ("s2", AgentKind::Claude),
            ("s3", AgentKind::Codex),
        ]
        .into_iter()
        .map(|(id, kind)| (id.to_string(), kind))
        .collect()
    }

    const CLAUDE: AgentKind = AgentKind::Claude;

    #[test]
    fn the_first_look_counts_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let mut counted = Counted::load(dir.path());
        let totals = [used("s1", "opus", 10, 1.0)];
        assert!(counted.grow(&totals, &kinds(), at(1)).is_empty());
        assert!(counted.grow(&totals, &kinds(), at(2)).is_empty());
    }

    #[test]
    fn growth_is_counted_once() {
        let dir = tempfile::tempdir().unwrap();
        let mut counted = Counted::load(dir.path());
        counted.grow(&[used("s1", "opus", 10, 1.0)], &kinds(), at(1));
        let totals = [used("s1", "opus", 15, 1.5)];
        let expected = [row(1, CLAUDE, "opus", 5, 0.5)];
        assert_eq!(counted.grow(&totals, &kinds(), at(2)), expected);
        assert_eq!(counted.grow(&totals, &kinds(), at(3)), expected);
    }

    #[test]
    fn agents_of_one_tool_and_model_share_a_row_that_keeps_its_since() {
        let dir = tempfile::tempdir().unwrap();
        let mut counted = Counted::load(dir.path());
        counted.grow(&[used("s1", "opus", 10, 1.0)], &kinds(), at(1));
        counted.grow(&[used("s1", "opus", 10, 1.0)], &kinds(), at(2));
        // s2 and s3 appear after the first look: their whole totals are growth.
        let rows = counted.grow(
            &[
                used("s1", "opus", 11, 1.0),
                used("s2", "opus", 2, 0.5),
                used("s3", "gpt", 3, 0.0),
            ],
            &kinds(),
            at(3),
        );
        assert_eq!(
            rows,
            [
                row(2, CLAUDE, "opus", 3, 0.5),
                row(2, AgentKind::Codex, "gpt", 3, 0.0),
            ]
        );
        let rows = counted.grow(&[used("s1", "opus", 12, 1.0)], &kinds(), at(4));
        assert_eq!(rows[0], row(2, CLAUDE, "opus", 4, 0.5));
        // s2 and s3 are gone; their part stays.
        assert_eq!(rows.len(), 2);
    }

    #[test]
    fn a_restart_counts_what_grew_meanwhile_and_nothing_twice() {
        let dir = tempfile::tempdir().unwrap();
        let mut counted = Counted::load(dir.path());
        counted.grow(&[used("s1", "opus", 10, 1.0)], &kinds(), at(1));
        counted.grow(&[used("s1", "opus", 15, 1.5)], &kinds(), at(2));
        counted.save().unwrap();

        let mut counted = Counted::load(dir.path());
        // Grown meanwhile, and an agent that the file does not know.
        let totals = [used("s1", "opus", 17, 1.75), used("s2", "haiku", 4, 0.5)];
        let expected = [
            row(9, CLAUDE, "haiku", 4, 0.5),
            row(9, CLAUDE, "opus", 2, 0.25),
        ];
        assert_eq!(counted.grow(&totals, &kinds(), at(10)), expected);
        assert_eq!(counted.grow(&totals, &kinds(), at(11)), expected);
    }

    #[test]
    fn a_restart_without_growth_dates_a_later_row_from_the_look_before() {
        let dir = tempfile::tempdir().unwrap();
        let mut counted = Counted::load(dir.path());
        counted.grow(&[used("s1", "opus", 10, 1.0)], &kinds(), at(1));
        counted.save().unwrap();
        let mut counted = Counted::load(dir.path());
        counted.grow(&[used("s1", "opus", 10, 1.0)], &kinds(), at(10));
        let rows = counted.grow(&[used("s1", "opus", 11, 1.0)], &kinds(), at(20));
        assert_eq!(rows, [row(10, CLAUDE, "opus", 1, 0.0)]);
    }

    #[test]
    fn a_save_before_any_look_still_makes_the_next_look_the_first() {
        let dir = tempfile::tempdir().unwrap();
        let mut counted = Counted::load(dir.path());
        counted.installation_id();
        counted.save().unwrap();
        let mut counted = Counted::load(dir.path());
        let totals = [used("s1", "opus", 10, 1.0)];
        assert!(counted.grow(&totals, &kinds(), at(1)).is_empty());
    }

    #[test]
    fn a_smaller_total_counts_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let mut counted = Counted::load(dir.path());
        counted.grow(&[used("s1", "opus", 10, 1.0)], &kinds(), at(1));
        assert!(counted
            .grow(&[used("s1", "opus", 4, 0.5)], &kinds(), at(2))
            .is_empty());
        // The smaller total is remembered.
        let rows = counted.grow(&[used("s1", "opus", 6, 0.75)], &kinds(), at(3));
        assert_eq!(rows, [row(2, CLAUDE, "opus", 2, 0.25)]);
        // Tokens that grow while the cost falls still count.
        let rows = counted.grow(&[used("s1", "opus", 7, 0.25)], &kinds(), at(4));
        assert_eq!(rows, [row(2, CLAUDE, "opus", 3, 0.25)]);
    }

    #[test]
    fn a_cost_that_is_no_number_is_not_counted_or_written() {
        let dir = tempfile::tempdir().unwrap();
        let mut counted = Counted::load(dir.path());
        counted.grow(&[used("s1", "opus", 10, 1.0)], &kinds(), at(1));
        for (tokens, cost) in [(11, f64::NAN), (12, f64::INFINITY)] {
            let rows = counted.grow(&[used("s1", "opus", tokens, cost)], &kinds(), at(2));
            assert_eq!(rows[0].cost_usd, 0.0);
        }
        counted.save().unwrap();
        let mut counted = Counted::load(dir.path());
        let rows = counted.grow(&[used("s1", "opus", 13, 1.5)], &kinds(), at(10));
        assert_eq!(rows, [row(9, CLAUDE, "opus", 1, 0.5)]);
    }

    #[test]
    fn a_session_of_no_known_tool_is_skipped_and_not_remembered() {
        let dir = tempfile::tempdir().unwrap();
        let mut counted = Counted::load(dir.path());
        counted.grow(&[used("gone", "opus", 10, 1.0)], &kinds(), at(1));
        assert!(counted
            .grow(&[used("gone", "opus", 20, 2.0)], &kinds(), at(2))
            .is_empty());
        counted.save().unwrap();
        let file = std::fs::read_to_string(dir.path().join("telemetry.json")).unwrap();
        assert!(!file.contains("gone"));
    }

    #[test]
    fn a_broken_file_is_a_first_look() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("telemetry.json"), "{\"id\": ").unwrap();
        let mut counted = Counted::load(dir.path());
        let totals = [used("s1", "opus", 10, 1.0)];
        assert!(counted.grow(&totals, &kinds(), at(1)).is_empty());
        counted.save().unwrap();
    }

    #[test]
    fn the_file_names_no_agent_by_name() {
        let dir = tempfile::tempdir().unwrap();
        // What a crash left behind does not stand in the way, nor lends the new file its mode.
        let leftover = dir.path().join("telemetry.json.new");
        std::fs::write(&leftover, "old").unwrap();
        std::fs::set_permissions(&leftover, std::fs::Permissions::from_mode(0o644)).unwrap();
        let mut counted = Counted::load(dir.path());
        let id = counted.installation_id();
        counted.grow(&[used("s1", "opus", 10, 1.0)], &kinds(), at(1));
        counted.save().unwrap();

        let path = dir.path().join("telemetry.json");
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        assert!(!leftover.exists());
        let file: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        assert_eq!(
            file,
            serde_json::json!({
                "id": id,
                "counted": {"s1": {"opus": {
                    "input": 10, "output": 20, "cache_read": 30, "cache_write": 40,
                    "cost_usd": 1.0
                }}}
            })
        );
    }

    #[test]
    fn the_id_stays_the_same() {
        let dir = tempfile::tempdir().unwrap();
        let mut counted = Counted::load(dir.path());
        let id = counted.installation_id();
        assert!(!id.is_empty());
        assert_eq!(counted.installation_id(), id);
        counted.save().unwrap();
        assert_eq!(Counted::load(dir.path()).installation_id(), id);
        let other = tempfile::tempdir().unwrap();
        assert_ne!(Counted::load(other.path()).installation_id(), id);
    }

    #[test]
    fn forgetting_keeps_the_id_and_counts_nothing_of_the_time_off() {
        let dir = tempfile::tempdir().unwrap();
        let mut counted = Counted::load(dir.path());
        let id = counted.installation_id();
        counted.grow(&[used("s1", "opus", 10, 1.0)], &kinds(), at(1));
        counted.grow(&[used("s1", "opus", 15, 1.5)], &kinds(), at(2));
        counted.save().unwrap();
        counted.forget().unwrap();

        let totals = [used("s1", "opus", 30, 3.0)];
        // Core restarted while off.
        let mut restarted = Counted::load(dir.path());
        assert_eq!(restarted.installation_id(), id);
        assert!(restarted.grow(&totals, &kinds(), at(3)).is_empty());
        // Or it kept running: its running totals go on.
        assert_eq!(counted.installation_id(), id);
        assert_eq!(
            counted.grow(&totals, &kinds(), at(3)),
            [row(1, CLAUDE, "opus", 5, 0.5)]
        );
    }

    #[test]
    fn forgetting_writes_no_file_where_there_is_none() {
        let dir = tempfile::tempdir().unwrap();
        let mut counted = Counted::load(dir.path());
        counted.grow(&[used("s1", "opus", 10, 1.0)], &kinds(), at(1));
        counted.forget().unwrap();
        assert!(!dir.path().join("telemetry.json").exists());
    }

    #[test]
    fn a_clone_does_not_change_what_was_counted() {
        let dir = tempfile::tempdir().unwrap();
        let mut counted = Counted::load(dir.path());
        counted.grow(&[used("s1", "opus", 10, 1.0)], &kinds(), at(1));
        let totals = [used("s1", "opus", 15, 1.5)];
        let preview = counted.clone().grow(&totals, &kinds(), at(2));
        assert_eq!(counted.grow(&totals, &kinds(), at(2)), preview);
    }
}
