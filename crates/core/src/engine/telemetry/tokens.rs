//! Tokens and cost: the growth of the store's totals, and `<data>/telemetry.json`, which keeps
//! the installation's id and what was counted.

use super::{own_file, TokenRow};
use chrono::{DateTime, TimeDelta, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use switchyard_proto::{AgentKind, TokenUsage};
use switchyard_store::UsageOfModel;

const FILE: &str = "telemetry.json";
/// No more of the file is read.
const MOST_READ: u64 = 16 * 1024 * 1024;
/// A cost that grows by less is the same sum added up in another order.
const LEAST_COST: f64 = 1e-9;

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

/// By session id, then by `key_of` the engine and model.
type Looked = BTreeMap<String, BTreeMap<String, Seen>>;

/// Two engines of an agent may name a model alike. Without a known engine, and in a file from
/// before engines were counted apart, the key is the model alone.
fn key_of(agent: AgentKind, model: &str) -> String {
    format!("{agent:?}\t{model}")
}

/// `telemetry.json`. The two are read apart, so that a count this version cannot read does not
/// lose the id.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Stored<T> {
    id: Option<String>,
    /// None: nothing was looked at since telemetry was switched on.
    counted: T,
}

fn read(path: &Path) -> (Option<String>, Option<Looked>) {
    let mut text = Vec::new();
    let found = std::fs::File::open(path)
        .and_then(|file| file.take(MOST_READ).read_to_end(&mut text))
        .is_ok();
    let stored: Stored<serde_json::Value> = found
        .then(|| serde_json::from_slice(&text).ok())
        .flatten()
        .unwrap_or_default();
    (
        stored.id,
        serde_json::from_value(stored.counted).unwrap_or_default(),
    )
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
    /// The text of the last save that worked: a save of the same text writes nothing.
    saved: Option<Vec<u8>>,
}

impl Counted {
    /// A file that is missing or cannot be read counts as a first look.
    pub(crate) fn load(data_dir: &Path) -> Counted {
        let path = data_dir.join(FILE);
        let (id, seen) = read(&path);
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

    /// Adds the growth since the last look to the running totals and gives them. A row's `since` is the time of the look before its first
    /// growth, or one second before `now` at the first growth after a start of Core.
    ///
    /// `now_totals` has to be the whole of the store: an agent that is not in it is forgotten,
    /// and counts whole if it comes back. A row whose tool is not known counts nothing: what was
    /// remembered of it stays, so that its growth counts once the tool is known.
    pub(crate) fn grow(
        &mut self,
        now_totals: &[UsageOfModel],
        now: DateTime<Utc>,
    ) -> Vec<TokenRow> {
        let since = self.looked_at.unwrap_or(now - TimeDelta::seconds(1));
        let first_look = self.seen.is_none();
        let before = self.seen.take().unwrap_or_default();
        let mut seen = Looked::new();
        for total in now_totals {
            let mut new = Seen::of(&total.usage);
            let models = before.get(&total.session_id);
            let kept = seen.entry(total.session_id.clone()).or_default();
            let Some(agent) = total.agent else {
                // All that was remembered of the model stays.
                let ending = format!("\t{}", total.model);
                let mut remembered = models
                    .into_iter()
                    .flatten()
                    .filter(|(key, _)| **key == total.model || key.ends_with(&ending))
                    .peekable();
                if remembered.peek().is_none() {
                    kept.insert(total.model.clone(), new);
                }
                kept.extend(remembered.map(|(key, old)| (key.clone(), *old)));
                continue;
            };
            let key = key_of(agent, &total.model);
            let old = models.and_then(|m| m.get(&key).or_else(|| m.get(&total.model)));
            if !first_look {
                self.add(agent, &total.model, old, &new, since);
            }
            // A cost that is no number leaves the last one that was.
            new.cost_usd = new.cost_usd.or(old.and_then(|old| old.cost_usd));
            kept.insert(key, new);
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
        // Cost without tokens is a new price list, not use.
        if [input, output, cache_read, cache_write] == [0; 4] {
            return;
        }
        let cost = match (old, new.cost_usd) {
            (None, Some(new)) => new,
            (Some(old), Some(new)) => old.cost_usd.map_or(0.0, |old| new - old),
            (_, None) => 0.0,
        };
        let cost = if cost < LEAST_COST { 0.0 } else { cost };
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

    /// Drops what was counted, so that the next look is a first one again and nothing of the
    /// time off is counted. The installation's id and the running totals stay. Memory only: off
    /// means no file, so the file keeps the old counts until the next [`Counted::save`].
    ///
    /// The sender therefore calls this before [`Counted::grow`] while the switch is off at a
    /// start of Core, and at the first look after switching on, and saves right after that look:
    /// a Core that stops before the save finds the old counts and takes the time off for use.
    pub(crate) fn forget(&mut self) {
        self.seen = None;
        self.looked_at = None;
    }

    /// Only the sender calls this, and only while the switch is on.
    pub(crate) fn save(&mut self) -> io::Result<()> {
        let Some(path) = &self.path else {
            return Err(io::Error::new(io::ErrorKind::NotFound, "no data folder"));
        };
        let text = serde_json::to_vec(&Stored {
            id: self.id.clone(),
            counted: self.seen.as_ref(),
        })?;
        if self.saved.as_ref() == Some(&text) {
            return Ok(());
        }
        own_file::write(path, &text)?;
        self.saved = Some(text);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn at(second: u32) -> DateTime<Utc> {
        format!("2026-12-26T10:00:{second:02}Z").parse().unwrap()
    }

    /// s3 is Codex's, `unknown` has no known tool, the rest are Claude Code's.
    fn used(session: &str, model: &str, tokens: u64, cost: f64) -> UsageOfModel {
        UsageOfModel {
            agent: match session {
                "unknown" => None,
                "s3" => Some(AgentKind::Codex),
                _ => Some(CLAUDE),
            },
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

    const CLAUDE: AgentKind = AgentKind::Claude;

    #[test]
    fn the_first_look_counts_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let mut counted = Counted::load(dir.path());
        let totals = [used("s1", "opus", 10, 1.0)];
        assert!(counted.grow(&totals, at(1)).is_empty());
        assert!(counted.grow(&totals, at(2)).is_empty());
    }

    #[test]
    fn growth_is_counted_once() {
        let dir = tempfile::tempdir().unwrap();
        let mut counted = Counted::load(dir.path());
        counted.grow(&[used("s1", "opus", 10, 1.0)], at(1));
        let totals = [used("s1", "opus", 15, 1.5)];
        let expected = [row(1, CLAUDE, "opus", 5, 0.5)];
        assert_eq!(counted.grow(&totals, at(2)), expected);
        assert_eq!(counted.grow(&totals, at(3)), expected);
    }

    #[test]
    fn agents_of_one_tool_and_model_share_a_row_that_keeps_its_since() {
        let dir = tempfile::tempdir().unwrap();
        let mut counted = Counted::load(dir.path());
        counted.grow(&[used("s1", "opus", 10, 1.0)], at(1));
        counted.grow(&[used("s1", "opus", 10, 1.0)], at(2));
        // s2 and s3 appear after the first look: their whole totals are growth.
        let rows = counted.grow(
            &[
                used("s1", "opus", 11, 1.0),
                used("s2", "opus", 2, 0.5),
                used("s3", "gpt", 3, 0.0),
            ],
            at(3),
        );
        assert_eq!(
            rows,
            [
                row(2, CLAUDE, "opus", 3, 0.5),
                row(2, AgentKind::Codex, "gpt", 3, 0.0),
            ]
        );
        let rows = counted.grow(&[used("s1", "opus", 12, 1.0)], at(4));
        assert_eq!(rows[0], row(2, CLAUDE, "opus", 4, 0.5));
        // s2 and s3 are gone; their part stays.
        assert_eq!(rows.len(), 2);
    }

    #[test]
    fn a_restart_counts_what_grew_meanwhile_and_nothing_twice() {
        let dir = tempfile::tempdir().unwrap();
        let mut counted = Counted::load(dir.path());
        counted.grow(&[used("s1", "opus", 10, 1.0)], at(1));
        counted.grow(&[used("s1", "opus", 15, 1.5)], at(2));
        counted.save().unwrap();

        let mut counted = Counted::load(dir.path());
        // Grown meanwhile, and an agent that the file does not know.
        let totals = [used("s1", "opus", 17, 1.75), used("s2", "haiku", 4, 0.5)];
        let expected = [
            row(9, CLAUDE, "haiku", 4, 0.5),
            row(9, CLAUDE, "opus", 2, 0.25),
        ];
        assert_eq!(counted.grow(&totals, at(10)), expected);
        assert_eq!(counted.grow(&totals, at(11)), expected);
    }

    #[test]
    fn a_restart_without_growth_dates_a_later_row_from_the_look_before() {
        let dir = tempfile::tempdir().unwrap();
        let mut counted = Counted::load(dir.path());
        counted.grow(&[used("s1", "opus", 10, 1.0)], at(1));
        counted.save().unwrap();
        let mut counted = Counted::load(dir.path());
        counted.grow(&[used("s1", "opus", 10, 1.0)], at(10));
        let rows = counted.grow(&[used("s1", "opus", 11, 1.0)], at(20));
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
        assert!(counted.grow(&totals, at(1)).is_empty());
    }

    #[test]
    fn a_smaller_total_counts_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let mut counted = Counted::load(dir.path());
        counted.grow(&[used("s1", "opus", 10, 1.0)], at(1));
        assert!(counted
            .grow(&[used("s1", "opus", 4, 0.5)], at(2))
            .is_empty());
        // The smaller total is remembered.
        let rows = counted.grow(&[used("s1", "opus", 6, 0.75)], at(3));
        assert_eq!(rows, [row(2, CLAUDE, "opus", 2, 0.25)]);
        // Tokens that grow while the cost falls still count.
        let rows = counted.grow(&[used("s1", "opus", 7, 0.25)], at(4));
        assert_eq!(rows, [row(2, CLAUDE, "opus", 3, 0.25)]);
    }

    #[test]
    fn a_cost_that_is_no_number_is_not_counted_or_written() {
        let dir = tempfile::tempdir().unwrap();
        let mut counted = Counted::load(dir.path());
        counted.grow(&[used("s1", "opus", 10, 1.0)], at(1));
        for (tokens, cost) in [(11, f64::NAN), (12, f64::INFINITY)] {
            let rows = counted.grow(&[used("s1", "opus", tokens, cost)], at(2));
            assert_eq!(rows[0].cost_usd, 0.0);
        }
        counted.save().unwrap();
        let mut counted = Counted::load(dir.path());
        let rows = counted.grow(&[used("s1", "opus", 13, 1.5)], at(10));
        assert_eq!(rows, [row(9, CLAUDE, "opus", 1, 0.5)]);
    }

    #[test]
    fn use_between_the_last_look_and_a_removal_is_counted() {
        let dir = tempfile::tempdir().unwrap();
        let mut counted = Counted::load(dir.path());
        counted.grow(&[used("s1", "opus", 10, 1.0)], at(1));
        // Removed after using more: its rows stay in the store.
        let totals = [used("s1", "opus", 12, 1.5)];
        let expected = [row(1, CLAUDE, "opus", 2, 0.5)];
        assert_eq!(counted.grow(&totals, at(2)), expected);
        assert_eq!(counted.grow(&totals, at(3)), expected);
    }

    #[test]
    fn a_tool_unknown_for_one_look_counts_only_the_growth() {
        let dir = tempfile::tempdir().unwrap();
        let mut counted = Counted::load(dir.path());
        let mut known = used("s1", "opus", 10, 1.0);
        counted.grow(std::slice::from_ref(&known), at(1));
        let mut unknown = used("s1", "opus", 15, 1.5);
        unknown.agent = None;
        assert!(counted.grow(&[unknown], at(2)).is_empty());
        known = used("s1", "opus", 16, 1.75);
        assert_eq!(
            counted.grow(&[known], at(3)),
            [row(2, CLAUDE, "opus", 6, 0.75)]
        );
    }

    #[test]
    fn a_tool_unknown_at_first_sight_counts_nothing_of_it() {
        let dir = tempfile::tempdir().unwrap();
        let mut counted = Counted::load(dir.path());
        counted.grow(&[], at(1));
        assert!(counted
            .grow(&[used("unknown", "opus", 10, 1.0)], at(2))
            .is_empty());
        let mut later = used("unknown", "opus", 11, 1.0);
        later.agent = Some(CLAUDE);
        assert_eq!(
            counted.grow(&[later], at(3)),
            [row(2, CLAUDE, "opus", 1, 0.0)]
        );
    }

    #[test]
    fn an_agent_whose_rows_are_gone_leaves_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let mut counted = Counted::load(dir.path());
        counted.grow(&[used("gone", "opus", 10, 1.0)], at(1));
        counted.grow(&[], at(2));
        counted.save().unwrap();
        let file = std::fs::read_to_string(dir.path().join("telemetry.json")).unwrap();
        assert!(!file.contains("gone"));
    }

    #[test]
    fn a_new_price_list_counts_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let mut counted = Counted::load(dir.path());
        counted.grow(&[used("s1", "opus", 10, 1.0)], at(1));
        assert!(counted
            .grow(&[used("s1", "opus", 10, 3.0)], at(2))
            .is_empty());
        // Nor the first sight of a cost without tokens.
        let totals = [used("s1", "opus", 10, 3.0), used("s2", "opus", 0, 2.0)];
        assert!(counted.grow(&totals, at(3)).is_empty());
        // The new price is remembered.
        assert_eq!(
            counted.grow(&[used("s1", "opus", 11, 3.5)], at(4)),
            [row(3, CLAUDE, "opus", 1, 0.5)]
        );
    }

    #[test]
    fn a_cost_that_grows_by_less_than_a_billionth_is_not_counted() {
        let dir = tempfile::tempdir().unwrap();
        let mut counted = Counted::load(dir.path());
        counted.grow(&[used("s1", "opus", 10, 1.0)], at(1));
        let rows = counted.grow(&[used("s1", "opus", 11, 1.0 + 1e-12)], at(2));
        assert_eq!(rows, [row(1, CLAUDE, "opus", 1, 0.0)]);
    }

    #[test]
    fn a_broken_count_keeps_the_id() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("telemetry.json"),
            r#"{"id": "kept", "counted": {"s1": 5}}"#,
        )
        .unwrap();
        let mut counted = Counted::load(dir.path());
        assert_eq!(counted.installation_id(), "kept");
        assert!(counted
            .grow(&[used("s1", "opus", 10, 1.0)], at(1))
            .is_empty());
    }

    #[test]
    fn no_more_than_16_mb_of_the_file_is_read() {
        let dir = tempfile::tempdir().unwrap();
        let mut text = " ".repeat(16 * 1024 * 1024);
        text.push_str(r#"{"id": "beyond"}"#);
        std::fs::write(dir.path().join("telemetry.json"), text).unwrap();
        assert_ne!(Counted::load(dir.path()).installation_id(), "beyond");
    }

    #[test]
    fn a_broken_file_is_a_first_look() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("telemetry.json"), "{\"id\": ").unwrap();
        let mut counted = Counted::load(dir.path());
        let totals = [used("s1", "opus", 10, 1.0)];
        assert!(counted.grow(&totals, at(1)).is_empty());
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
        counted.grow(&[used("s1", "opus", 10, 1.0)], at(1));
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
                "counted": {"s1": {"Claude\topus": {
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
        let path = dir.path().join("telemetry.json");
        let mut counted = Counted::load(dir.path());
        let id = counted.installation_id();
        counted.grow(&[used("s1", "opus", 10, 1.0)], at(1));
        counted.grow(&[used("s1", "opus", 15, 1.5)], at(2));
        counted.save().unwrap();
        let file = std::fs::read(&path).unwrap();
        counted.forget();
        assert_eq!(std::fs::read(&path).unwrap(), file);

        let totals = [used("s1", "opus", 30, 3.0)];
        // It kept running: its running totals go on.
        assert_eq!(counted.installation_id(), id);
        assert_eq!(
            counted.grow(&totals, at(3)),
            [row(1, CLAUDE, "opus", 5, 0.5)]
        );
        // Core restarted while off: the sender forgets before it looks.
        let mut restarted = Counted::load(dir.path());
        restarted.forget();
        assert_eq!(restarted.installation_id(), id);
        assert!(restarted.grow(&totals, at(3)).is_empty());
    }

    #[test]
    fn forgetting_writes_no_file_where_there_is_none() {
        let dir = tempfile::tempdir().unwrap();
        let mut counted = Counted::load(dir.path());
        counted.grow(&[used("s1", "opus", 10, 1.0)], at(1));
        counted.forget();
        assert!(!dir.path().join("telemetry.json").exists());
    }

    #[test]
    fn a_clone_does_not_change_what_was_counted() {
        let dir = tempfile::tempdir().unwrap();
        let mut counted = Counted::load(dir.path());
        counted.grow(&[used("s1", "opus", 10, 1.0)], at(1));
        let totals = [used("s1", "opus", 15, 1.5)];
        let preview = counted.clone().grow(&totals, at(2));
        assert_eq!(counted.grow(&totals, at(2)), preview);
    }

    #[test]
    fn a_save_without_growth_writes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("telemetry.json");
        let mut counted = Counted::load(dir.path());
        counted.grow(&[used("s1", "opus", 10, 1.0)], at(1));
        counted.save().unwrap();
        std::fs::remove_file(&path).unwrap();
        counted.save().unwrap();
        assert!(!path.exists());

        counted.grow(&[used("s1", "opus", 15, 1.5)], at(2));
        counted.save().unwrap();
        assert!(path.exists());
    }

    #[test]
    fn two_engines_of_one_agent_with_one_model_name_are_counted_apart() {
        let dir = tempfile::tempdir().unwrap();
        let mut counted = Counted::load(dir.path());
        let engines = |claude, codex| {
            let mut other = used("s1", "opus", codex, 0.0);
            other.agent = Some(AgentKind::Codex);
            [used("s1", "opus", claude, 0.0), other]
        };
        counted.grow(&engines(10, 100), at(1));
        assert!(counted.grow(&engines(10, 100), at(2)).is_empty());
        assert_eq!(
            counted.grow(&engines(11, 102), at(3)),
            [
                row(2, CLAUDE, "opus", 1, 0.0),
                row(2, AgentKind::Codex, "opus", 2, 0.0),
            ]
        );
    }

    #[test]
    fn a_count_from_before_engines_counts_only_the_growth() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("telemetry.json"),
            r#"{"id":"i","counted":{"s1":{"opus":{"input":10,"output":20,"cache_read":30,"cache_write":40,"cost_usd":1.0}}}}"#,
        )
        .unwrap();
        let mut counted = Counted::load(dir.path());
        let rows = counted.grow(&[used("s1", "opus", 12, 1.5)], at(10));
        assert_eq!(rows, [row(9, CLAUDE, "opus", 2, 0.5)]);
    }
}
