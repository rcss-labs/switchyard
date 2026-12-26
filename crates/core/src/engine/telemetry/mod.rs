//! Telemetry: figures about the agents, sent to a collector of the owner as OTLP JSON
//! (docs/api.md, "Telemetry"). This file holds the types that its parts share.
//!
//! Nothing of the owner's work is in these types. The only texts from an agent are a tool's
//! name, a subagent's type and [`SessionFacts`]; rendering lets each out only by its switch.

mod builtin;
mod own;
mod record;
mod render;
mod send;
mod tokens;

use super::*;
use std::collections::BTreeMap;
use switchyard_proto::{
    endpoint_problem, AgentKind, LimitWindowId, TelemetrySettings, TelemetryStatus, OWN_AUTO,
    OWN_LEAVE, OWN_SEND, STATE_OFF,
};

pub(super) use send::send_loop;

/// What the engine keeps for telemetry.
pub(crate) struct Telemetry {
    pub(crate) recorder: record::Recorder,
    // The sender's task removes this.
    #[allow(dead_code)]
    pub(crate) sender: send::SenderState,
}

impl Telemetry {
    pub(crate) fn new(started_at: DateTime<Utc>) -> Self {
        Self {
            recorder: record::Recorder::new(started_at),
            sender: Default::default(),
        }
    }
}

/// Upper bounds of the buckets of `wait.duration` and `turn.duration`, in seconds.
// The recorder's task removes this.
#[allow(dead_code)]
pub(crate) const SECONDS_BOUNDS: [f64; 12] = [
    1.0, 5.0, 15.0, 30.0, 60.0, 120.0, 300.0, 600.0, 1800.0, 3600.0, 7200.0, 14400.0,
];
/// Upper bounds of the buckets of `turn.tool_calls`.
// The recorder's task removes this.
#[allow(dead_code)]
pub(crate) const TOOL_CALL_BOUNDS: [f64; 9] = [0.0, 1.0, 2.0, 5.0, 10.0, 20.0, 50.0, 100.0, 200.0];
/// The name under which the recorder counts a tool or subagent type once it keeps 200
/// different names that are not built in.
// The recorder's task removes this.
#[allow(dead_code)]
pub(crate) const OTHER_NAME: &str = "other";

/// A running total of one series.
///
/// Prometheus counts a total's first value only when `startTimeUnixNano` is the moment that
/// series appeared, not Core's start, so each carries its own `since`: for time in a state the
/// moment that state was first entered, for counts the time of the first event. Rendering
/// writes it at least 1 ms before the point's time.
#[derive(Debug, Clone, std::marker::Copy, PartialEq)]
// The recorder's task removes this.
#[allow(dead_code)]
pub(crate) struct Total<T> {
    pub since: DateTime<Utc>,
    pub value: T,
}

impl<T: std::ops::AddAssign + std::marker::Copy> Total<T> {
    /// Adds another part of the same series; the earliest `since` wins.
    // The recorder's and the renderer's tasks remove this.
    #[allow(dead_code)]
    pub(crate) fn add(&mut self, other: &Total<T>) {
        self.since = self.since.min(other.since);
        self.value += other.value;
    }
}

/// A histogram's running totals.
#[derive(Debug, Clone, PartialEq)]
// The recorder's task removes this.
#[allow(dead_code)]
pub(crate) struct Histogram {
    /// The time of the first value; as in [`Total`].
    pub since: DateTime<Utc>,
    /// How many values fell into each bucket, not cumulated: one more entry than there are
    /// bounds. A value belongs to the first bound it is not above; the last entry is above all.
    pub buckets: Vec<u64>,
    /// Of all values.
    pub sum: f64,
    /// Of all values; the sum of `buckets`.
    pub count: u64,
}

impl Histogram {
    /// Adds another part of the same series, with the same bounds; the earliest `since` wins.
    // The recorder's and the renderer's tasks remove this.
    #[allow(dead_code)]
    pub(crate) fn merge(&mut self, other: &Histogram) {
        debug_assert_eq!(self.buckets.len(), other.buckets.len());
        self.since = self.since.min(other.since);
        for (bucket, more) in self.buckets.iter_mut().zip(&other.buckets) {
            *bucket += more;
        }
        self.sum += other.sum;
        self.count += other.count;
    }
}

/// What the gauge and the time are told apart by. `Done` and `Failed` are in the gauge only.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
// The recorder's task removes this.
#[allow(dead_code)]
pub(crate) enum AgentState {
    Preparing,
    Working,
    Waiting,
    Review,
    /// Stopped by a limit of the plan, whatever its session's state says.
    Limit,
    Done,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
// The recorder's task removes this.
#[allow(dead_code)]
pub(crate) enum WaitReason {
    Question,
    YourTurn,
    Terminal,
    Interrupted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
// The recorder's task removes this.
#[allow(dead_code)]
pub(crate) enum TurnOutcome {
    Ok,
    Error,
    Interrupted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
// The recorder's task removes this.
#[allow(dead_code)]
pub(crate) enum FailureKind {
    Turn,
    Agent,
}

/// Which agent it is. This part of a [`Key`] goes when the agent is removed.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
// The recorder's and the renderer's tasks remove this.
#[allow(dead_code)]
pub(crate) struct SessionFacts {
    /// For the recorder's bookkeeping only. It never leaves: not in a request, a preview or a
    /// file.
    pub id: String,
    /// `agent_name`, with the switch `agents`.
    pub name: String,
}

/// Whose figure it is.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
// The recorder's and the renderer's tasks remove this.
#[allow(dead_code)]
pub(crate) struct Key {
    pub agent: AgentKind,
    /// `local` or the host's name; without the switch `hosts` it leaves as `local` or `host`.
    pub host: String,
    /// The last part of the repository's path, never more of it; `repository`, with the switch
    /// `repositories`. None for an agent without one.
    pub repository: Option<String>,
    /// None: what agents that no longer exist added, folded together without their names. Host
    /// and repository stay in the key, so that no series falls when an agent is removed: a total
    /// that falls is a restart to Prometheus, which then counts it twice. For the same reason
    /// rendering with the switch `agents` leaves a key without a session out: the removed agent's
    /// own series ends, and no nameless one takes its figures over.
    pub session: Option<SessionFacts>,
}

/// The recorder's figures at one time: the spec's table without tokens, cost and limits, which
/// are in [`Extra`]. Everything but the gauge `agents` is a running total with its own `since`.
///
/// Several keys can look alike once the switches hid what tells them apart: rendering adds them.
#[derive(Debug, Clone, Default, PartialEq)]
// The renderer's task removes this.
#[allow(dead_code)]
pub(crate) struct Copy {
    pub at: DateTime<Utc>,
    pub started_at: DateTime<Utc>,
    /// `switchyard.agents`: how many agents that exist are in each state now. A state that had
    /// agents once stays, with 0.
    pub agents: BTreeMap<(Key, AgentState), u64>,
    /// `switchyard.agent.time`: seconds in each state up to `at`.
    pub time: BTreeMap<(Key, AgentState), Total<f64>>,
    /// `switchyard.wait.duration`, buckets [`SECONDS_BOUNDS`].
    pub waits: BTreeMap<(Key, WaitReason), Histogram>,
    /// `switchyard.turn.duration`, buckets [`SECONDS_BOUNDS`].
    pub turns: BTreeMap<(Key, TurnOutcome), Histogram>,
    /// `switchyard.turn.tool_calls`, buckets [`TOOL_CALL_BOUNDS`].
    pub turn_tool_calls: BTreeMap<Key, Histogram>,
    /// `switchyard.tool.calls`, by the tool's name as it came and whether the call failed.
    pub tool_calls: BTreeMap<(Key, String, bool), Total<u64>>,
    /// `switchyard.subagents`, by the type as it came.
    pub subagents: BTreeMap<(Key, String), Total<u64>>,
    /// `switchyard.failures`.
    pub failures: BTreeMap<(Key, FailureKind), Total<u64>>,
    /// `switchyard.limit.stops`.
    pub limit_stops: BTreeMap<Key, Total<u64>>,
}

/// What is left out for one tool's agents, because the tool sends it itself. In the map given to
/// rendering, a kind that is not there leaves out nothing.
#[derive(Debug, Clone, std::marker::Copy, Default, PartialEq, Eq)]
pub(crate) struct Leaves {
    pub tokens: bool,
    pub cost: bool,
    /// Not the histogram of tool calls in a turn, which no tool has.
    pub tool_calls: bool,
    /// Claude Code only: Codex sends none.
    pub subagents: bool,
}

/// What the sender reads beside the recorder.
#[derive(Debug, Clone, Default, PartialEq)]
// The renderer's and the sender's tasks remove this.
#[allow(dead_code)]
pub(crate) struct Extra {
    pub tokens: Vec<TokenRow>,
    pub limits: Vec<LimitRow>,
}

/// `switchyard.tokens` and `switchyard.cost` of one tool and model: running totals since Core
/// started. At most one row for each tool and model.
#[derive(Debug, Clone, PartialEq)]
// The tokens' and the renderer's tasks remove this.
#[allow(dead_code)]
pub(crate) struct TokenRow {
    /// Where these totals' series begin: the time of the previous look, or one second before
    /// `now` at the first growth after a start of Core. Set when the row first has growth and
    /// kept from then on. It holds for all four types and the cost, so rendering sends them all
    /// from the row's first send, zeros too: a type that came later would lose its first value.
    pub since: DateTime<Utc>,
    pub agent: AgentKind,
    pub model: String,
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    /// Estimated, in US dollars.
    pub cost_usd: f64,
}

/// `switchyard.limit.used`: one window of one login, when its use is known.
#[derive(Debug, Clone, PartialEq)]
// The sender's and the renderer's tasks remove this.
#[allow(dead_code)]
pub(crate) struct LimitRow {
    pub agent: AgentKind,
    /// Set for a host whose login differs from this computer's. It leaves as `host` without the
    /// switch `hosts`; rows that then look alike become one with the largest `used`.
    pub host: Option<String>,
    /// `window`: the wire word of this id.
    pub window: LimitWindowId,
    /// Tells apart two windows that are `Other`.
    pub minutes: u32,
    /// 0 to 1.
    pub used: f64,
}

/// Why `Settings.telemetry` is not saved. What is stored already never stands in the way of
/// switching telemetry off, nor does a word that a newer version stored.
pub(super) fn settings_problem(
    now: &TelemetrySettings,
    stored: &TelemetrySettings,
) -> Option<String> {
    let kept_while_off = !now.on && now.endpoint == stored.endpoint;
    if let Some(problem) = endpoint_problem(&now.endpoint).filter(|_| !kept_while_off) {
        return Some(problem.into());
    }
    let known = |word: &str, stored: &str| {
        word == stored || [OWN_AUTO, OWN_SEND, OWN_LEAVE].contains(&word)
    };
    (!known(&now.own.claude, &stored.own.claude) || !known(&now.own.codex, &stored.own.codex))
        .then(|| format!("a tool's own telemetry is {OWN_AUTO}, {OWN_SEND} or {OWN_LEAVE}"))
}

impl Engine {
    pub(super) async fn telemetry_status(&self) -> ApiResult {
        // Not built yet: it always says off.
        to_value(&TelemetryStatus {
            state: STATE_OFF.into(),
            ..Default::default()
        })
    }

    pub(super) async fn telemetry_preview(&self) -> ApiResult {
        Err(conflict("not built yet"))
    }

    pub(super) async fn telemetry_test(&self) -> ApiResult {
        Err(conflict("not built yet"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(second: u32) -> DateTime<Utc> {
        format!("2026-12-26T10:00:{second:02}Z").parse().unwrap()
    }

    #[test]
    fn what_is_stored_already_does_not_block_switching_off() {
        let mut stored = TelemetrySettings {
            on: true,
            endpoint: "http://collector.example".into(),
            ..Default::default()
        };
        stored.own.claude = "ask".into();
        let off = TelemetrySettings {
            on: false,
            ..stored.clone()
        };
        assert_eq!(settings_problem(&off, &stored), None);
        // Switched on, the address has to be allowed.
        assert!(settings_problem(&stored, &stored).is_some());
        // Another unknown word, and another address that is not allowed, are refused.
        let mut other = off.clone();
        other.own.claude = "never".into();
        assert!(settings_problem(&other, &stored).is_some());
        let other = TelemetrySettings {
            endpoint: "http://other.example".into(),
            ..off
        };
        assert!(settings_problem(&other, &stored).is_some());
    }

    #[test]
    fn parts_that_are_added_keep_the_earliest_since() {
        let mut total = Total {
            since: at(20),
            value: 2u64,
        };
        total.add(&Total {
            since: at(10),
            value: 3,
        });
        total.add(&Total {
            since: at(30),
            value: 1,
        });
        assert_eq!((total.since, total.value), (at(10), 6));

        let mut histogram = Histogram {
            since: at(20),
            buckets: vec![1, 0],
            sum: 1.5,
            count: 1,
        };
        histogram.merge(&Histogram {
            since: at(10),
            buckets: vec![0, 2],
            sum: 4.0,
            count: 2,
        });
        assert_eq!(
            histogram,
            Histogram {
                since: at(10),
                buckets: vec![1, 2],
                sum: 5.5,
                count: 3,
            }
        );
    }
}
