//! Sample usage history, machine load and tool files for the fake Core and for tests.
//! Numbers are made up; nothing here is shipped in the product.

use crate::api_types::{ToolFile, ToolFileKind, UsageHistory, UsageSession, UsageState};
use chrono::{DateTime, Duration, NaiveDate, TimeZone, Utc};
use std::collections::BTreeMap;
use switchyard_proto::*;

struct Spec {
    id: &'static str,
    name: &'static str,
    agent: AgentKind,
    repo: Option<&'static str>,
    state: Option<SessionState>,
    model: Option<&'static str>,
    /// Days before today when the work started, and for how many days it went on.
    start: i64,
    length: i64,
    cost: f64,
    tokens: u64,
    worked_hours: Option<f64>,
    waited_hours: Option<f64>,
    allowed: u32,
    denied: u32,
    pull_request: bool,
}

const SPECS: &[Spec] = &[
    Spec {
        id: "ag-docdb",
        name: "Move dev Mongo to DocumentDB",
        agent: AgentKind::Claude,
        repo: Some("infra"),
        state: Some(SessionState::WaitingOnMe),
        model: Some("claude-opus-5-5"),
        start: 6,
        length: 7,
        cost: 31.63,
        tokens: 6_200_000,
        worked_hours: Some(16.0),
        waited_hours: Some(4.0),
        allowed: 14,
        denied: 1,
        pull_request: false,
    },
    Spec {
        id: "ag-review",
        name: "Tighten S3 bucket policy",
        agent: AgentKind::Claude,
        repo: Some("infra"),
        state: Some(SessionState::Review),
        model: Some("claude-opus-5-5"),
        start: 12,
        length: 6,
        cost: 24.84,
        tokens: 4_900_000,
        worked_hours: Some(11.0),
        waited_hours: Some(11.2),
        allowed: 9,
        denied: 0,
        pull_request: true,
    },
    Spec {
        id: "ag-done",
        name: "Bump pinned base images",
        agent: AgentKind::Codex,
        repo: Some("infra"),
        state: Some(SessionState::Done),
        model: Some("gpt-5-codex"),
        start: 20,
        length: 8,
        cost: 21.02,
        tokens: 5_100_000,
        worked_hours: Some(19.0),
        waited_hours: Some(2.8),
        allowed: 21,
        denied: 2,
        pull_request: true,
    },
    Spec {
        id: "ag-flaky",
        name: "Fix flaky retry test",
        agent: AgentKind::Codex,
        repo: Some("infra"),
        state: Some(SessionState::WaitingOnMe),
        model: Some("gpt-5-codex"),
        start: 3,
        length: 4,
        cost: 16.75,
        tokens: 4_400_000,
        worked_hours: Some(8.0),
        waited_hours: Some(0.8),
        allowed: 5,
        denied: 0,
        pull_request: false,
    },
    Spec {
        id: "ag-certs",
        name: "Rotate Jenkins agent certs",
        agent: AgentKind::Claude,
        repo: Some("ci-tools"),
        state: Some(SessionState::Running),
        model: Some("claude-sonnet-5-5"),
        start: 8,
        length: 9,
        cost: 14.20,
        tokens: 3_600_000,
        worked_hours: Some(13.0),
        waited_hours: Some(9.6),
        allowed: 7,
        denied: 1,
        pull_request: false,
    },
    Spec {
        id: "ag-failed",
        name: "Fix flaky Terraform lint job",
        agent: AgentKind::Claude,
        repo: Some("ci-tools"),
        state: Some(SessionState::Failed),
        model: Some("claude-sonnet-5-5"),
        start: 26,
        length: 5,
        cost: 7.50,
        tokens: 2_000_000,
        worked_hours: Some(5.6),
        waited_hours: Some(2.0),
        allowed: 3,
        denied: 0,
        pull_request: false,
    },
    Spec {
        id: "ag-scratch",
        name: "Untitled agent",
        agent: AgentKind::Claude,
        repo: None,
        state: Some(SessionState::Running),
        model: Some("claude-haiku-5-5"),
        start: 1,
        length: 2,
        cost: 1.06,
        tokens: 900_000,
        worked_hours: Some(2.4),
        waited_hours: Some(0.6),
        allowed: 0,
        denied: 0,
        pull_request: false,
    },
    Spec {
        id: "ag-cache",
        name: "Move CI cache to S3",
        agent: AgentKind::Codex,
        repo: Some("ci-tools"),
        state: Some(SessionState::Done),
        model: Some("gpt-5-codex"),
        start: 58,
        length: 14,
        cost: 28.40,
        tokens: 6_800_000,
        worked_hours: Some(22.0),
        waited_hours: Some(6.1),
        allowed: 18,
        denied: 3,
        pull_request: true,
    },
    Spec {
        id: "ag-gone",
        name: "Spike: queue depth alarm",
        agent: AgentKind::Claude,
        repo: Some("ci-tools"),
        state: None,
        model: Some("claude-opus-5-5"),
        start: 25,
        length: 3,
        cost: 4.10,
        tokens: 800_000,
        worked_hours: Some(1.5),
        waited_hours: Some(0.2),
        allowed: 2,
        denied: 0,
        pull_request: false,
    },
    Spec {
        id: "ag-old",
        name: "Split the network module",
        agent: AgentKind::Claude,
        repo: Some("infra"),
        state: Some(SessionState::Done),
        model: None,
        start: 29,
        length: 10,
        cost: 41.10,
        tokens: 8_300_000,
        worked_hours: None,
        waited_hours: None,
        allowed: 0,
        denied: 0,
        pull_request: true,
    },
];

fn midnight(day: NaiveDate) -> DateTime<Utc> {
    Utc.from_utc_datetime(&day.and_hms_opt(8, 0, 0).unwrap())
}

/// 90 days of usage ending on `today`. `usage.history` of the fake Core cuts it to the days asked for.
pub fn usage_history_ending(today: NaiveDate) -> UsageHistory {
    let mut entries = vec![];
    let mut sessions = vec![];
    for spec in SPECS {
        let weights: Vec<f64> = (0..spec.length)
            .map(|i| 1.0 + ((i * 7 + spec.start) as f64).sin() * 0.7)
            .collect();
        let total: f64 = weights.iter().sum();
        for (i, weight) in weights.iter().enumerate() {
            let back = spec.start - i as i64;
            if back < 0 {
                continue;
            }
            let share = weight / total;
            entries.push(UsageEntry {
                day: today - Duration::days(back),
                session_id: spec.id.into(),
                model: spec.model.map(str::to_string),
                usage: TokenUsage {
                    input_tokens: (spec.tokens as f64 * share * 0.7) as u64,
                    output_tokens: (spec.tokens as f64 * share * 0.3) as u64,
                    cache_read_tokens: (spec.tokens as f64 * share * 4.0) as u64,
                    cache_write_tokens: (spec.tokens as f64 * share * 0.4) as u64,
                    estimated_cost_usd: spec.cost * share,
                    unpriced_models: vec![],
                },
            });
        }
        sessions.push(UsageSession {
            id: spec.id.into(),
            name: Some(spec.name.into()),
            agent: Some(spec.agent),
            repo: spec.repo.map(str::to_string),
            state: spec.state.map_or(UsageState::Deleted, UsageState::Known),
            created_at: Some(midnight(today - Duration::days(spec.start))),
            ended_at: matches!(spec.state, Some(SessionState::Done) | None)
                .then(|| midnight(today - Duration::days((spec.start - spec.length).max(0)))),
            worked_seconds: spec.worked_hours.map(|h| (h * 3600.0) as u64),
            waited_seconds: spec.waited_hours.map(|h| (h * 3600.0) as u64),
            approvals_allowed: spec.allowed,
            approvals_denied: spec.denied,
            pull_request: spec.pull_request,
        });
    }
    UsageHistory {
        from: today - Duration::days(89),
        to: today,
        times_since: Some(midnight(today - Duration::days(70))),
        entries,
        sessions,
    }
}

/// The same sample, ending on a fixed day, for tests that must not depend on the calendar. Thirty days.
pub fn sample_usage_history() -> UsageHistory {
    let today: NaiveDate = "2026-12-22".parse().unwrap();
    cut_usage_history(&usage_history_ending(today), 30)
}

/// What `usage.history {days}` answers from a longer history: only the last `days` days, and only the
/// agents that have an entry there, with their times cut to the part inside the period.
pub fn cut_usage_history(full: &UsageHistory, days: i64) -> UsageHistory {
    let to = full.to;
    let from = to - Duration::days(days - 1);
    let entries: Vec<UsageEntry> = full
        .entries
        .iter()
        .filter(|e| e.day >= from && e.day <= to)
        .cloned()
        .collect();
    let sessions = full
        .sessions
        .iter()
        .filter(|s| entries.iter().any(|e| e.session_id == s.id))
        .cloned()
        .map(|mut s| {
            let spec = SPECS.iter().find(|p| p.id == s.id);
            if let Some(spec) = spec {
                let first = spec.start;
                let last = (spec.start - spec.length + 1).max(0);
                let inside = (first.min(days - 1) - last + 1).max(0) as f64;
                let share = inside / (first - last + 1) as f64;
                s.worked_seconds = s.worked_seconds.map(|v| (v as f64 * share) as u64);
                s.waited_seconds = s.waited_seconds.map(|v| (v as f64 * share) as u64);
            }
            s
        })
        .collect();
    UsageHistory {
        from,
        to,
        times_since: full.times_since,
        entries,
        sessions,
    }
}

// ----- machine -----

struct Noise(u64);

impl Noise {
    fn new(seed: &str, extra: u64) -> Noise {
        Noise(
            seed.bytes()
                .fold(7u64, |a, b| a.wrapping_mul(31).wrapping_add(b as u64))
                .wrapping_add(extra.wrapping_mul(977)),
        )
    }
    fn next(&mut self) -> f64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (self.0 >> 40) as f64 / (1u64 << 24) as f64
    }
}

/// Slow drift with short bursts of work, ending at `now`.
fn wander(seed: &str, now: f64, count: usize, steady: bool, extra: u64) -> Vec<f64> {
    let mut noise = Noise::new(seed, extra);
    let mut level = if steady { 0.85 } else { 0.7 };
    let mut burst = 0;
    let mut out = vec![];
    for _ in 0..count {
        level = if steady {
            (level + (noise.next() - 0.44) * 0.02).clamp(0.8, 1.02)
        } else {
            (level + (noise.next() - 0.5) * 0.22).clamp(0.35, 1.15)
        };
        if burst > 0 {
            burst -= 1;
        } else if !steady && noise.next() > 0.93 {
            burst = 2 + (noise.next() * 4.0) as i32;
        }
        out.push(now * if burst > 0 { level * 1.7 } else { level });
    }
    let blend = if steady { 20 } else { 4 }.min(count);
    for k in 0..blend {
        let w = k as f64 / blend as f64;
        out[count - 1 - k] = now * (1.0 - w) + out[count - 1 - k] * w;
    }
    out
}

struct Live {
    id: &'static str,
    cpu: f64,
    memory_gb: f64,
    disk_mb: f64,
    network_mb: f64,
}

const LIVE: &[Live] = &[
    Live {
        id: "ag-certs",
        cpu: 27.0,
        memory_gb: 6.8,
        disk_mb: 14.0,
        network_mb: 1.2,
    },
    Live {
        id: "ag-scratch",
        cpu: 6.0,
        memory_gb: 1.8,
        disk_mb: 3.0,
        network_mb: 0.4,
    },
    Live {
        id: "ag-docdb",
        cpu: 1.0,
        memory_gb: 3.9,
        disk_mb: 0.0,
        network_mb: 0.0,
    },
    Live {
        id: "ag-flaky",
        cpu: 0.0,
        memory_gb: 0.5,
        disk_mb: 0.0,
        network_mb: 0.0,
    },
];

const GB: f64 = 1e9;
const MB: f64 = 1e6;

pub fn sample_machine(period: MachinePeriod, now: DateTime<Utc>) -> MachineStatus {
    let (count, step) = match period {
        MachinePeriod::Hour => (360usize, Duration::seconds(10)),
        MachinePeriod::Day => (1440usize, Duration::seconds(60)),
    };
    let extra = if period == MachinePeriod::Hour { 1 } else { 10 };
    let mut sessions_series: BTreeMap<&str, [Vec<f64>; 4]> = BTreeMap::new();
    for live in LIVE {
        sessions_series.insert(
            live.id,
            [
                wander(live.id, live.cpu, count, false, extra),
                wander(live.id, live.memory_gb * GB, count, true, extra),
                wander(live.id, live.disk_mb * MB, count, false, extra),
                wander(live.id, live.network_mb * MB, count, false, extra),
            ],
        );
    }
    let rest = [
        wander("rest", 13.0, count, false, extra),
        wander("rest", 11.5 * GB, count, true, extra),
        wander("rest", 4.0 * MB, count, false, extra),
        wander("rest", 0.8 * MB, count, false, extra),
    ];
    let mut history = vec![];
    for i in 0..count {
        let at = now - step * (count - 1 - i) as i32;
        let mut sessions = BTreeMap::new();
        let mut sums = [0.0f64; 4];
        for live in LIVE {
            let s = &sessions_series[live.id];
            let mut load = Load {
                cpu_percent: Some(s[0][i]),
                memory_bytes: Some(s[1][i] as u64),
                disk_bytes_per_second: Some(s[2][i]),
                network_bytes_per_second: Some(s[3][i]),
            };
            // A process that hides its counters: the figure is unknown, not zero.
            if live.id == "ag-flaky" {
                load.disk_bytes_per_second = None;
            }
            for (k, v) in [s[0][i], s[1][i], s[2][i], s[3][i]].into_iter().enumerate() {
                sums[k] += v;
            }
            sessions.insert(live.id.to_string(), load);
        }
        history.push(MachinePoint {
            at,
            total: Load {
                cpu_percent: Some((sums[0] + rest[0][i]).min(100.0)),
                memory_bytes: Some((sums[1] + rest[1][i]) as u64),
                disk_bytes_per_second: Some(sums[2] + rest[2][i]),
                network_bytes_per_second: Some(sums[3] + rest[3][i]),
            },
            sessions,
        });
    }
    let process = |name: &str, count: u32, cpu: f64, memory_mb: u64| ProcessGroup {
        name: name.into(),
        count,
        cpu_percent: cpu,
        memory_bytes: memory_mb * 1_000_000,
    };
    MachineStatus {
        cores: 12,
        memory_total_bytes: (36.0 * GB) as u64,
        disk_free_bytes: Some(212_000_000_000),
        interval_seconds: 10,
        history,
        sessions: vec![
            MachineSession {
                session_id: "ag-certs".into(),
                processes: vec![
                    process("cargo test", 2, 17.0, 2400),
                    process("rustc", 3, 6.0, 3100),
                    process("claude", 1, 3.0, 900),
                    process("git", 2, 1.0, 120),
                ],
                process_count: 9,
                folder_bytes: Some(1_900_000_000),
            },
            MachineSession {
                session_id: "ag-scratch".into(),
                processes: vec![
                    process("cargo check", 1, 4.0, 900),
                    process("claude", 1, 2.0, 900),
                ],
                process_count: 5,
                folder_bytes: Some(1_400_000_000),
            },
            MachineSession {
                session_id: "ag-docdb".into(),
                processes: vec![
                    process("terraform-ls", 1, 1.0, 3000),
                    process("claude", 1, 0.0, 900),
                ],
                process_count: 9,
                folder_bytes: Some(4_200_000_000),
            },
            MachineSession {
                session_id: "ag-flaky".into(),
                processes: vec![process("codex", 1, 0.0, 500)],
                process_count: 3,
                folder_bytes: None,
            },
        ],
        today: Some(MachineDay {
            since: now - Duration::hours(10),
            busiest_at: now - Duration::hours(3),
            busiest_cpu_percent: 88.0,
            peak_memory_bytes: (29.6 * GB) as u64,
            agents_written_bytes: Some(61_000_000_000),
        }),
    }
}

// ----- files of the AI tools -----

/// What the fake Core keeps for one file.
#[derive(Debug, Clone)]
pub struct FakeToolFile {
    pub file: ToolFile,
    pub content: String,
    pub revision: Option<String>,
}

fn tool_file(
    id: &str,
    agent: AgentKind,
    kind: ToolFileKind,
    name: &str,
    path: &str,
    content: Option<&str>,
    problem: Option<&str>,
) -> FakeToolFile {
    let exists = content.is_some() || problem.is_some();
    FakeToolFile {
        file: ToolFile {
            id: id.into(),
            agent: Some(agent),
            kind,
            name: name.into(),
            path: path.into(),
            exists,
            modified_at: exists.then(|| Utc::now() - Duration::hours(30)),
            size: content.map(|c| c.len() as u64).unwrap_or(0),
            problem: problem.map(str::to_string),
        },
        content: content.unwrap_or_default().into(),
        revision: content.map(|_| "rev-1".to_string()),
    }
}

pub fn sample_tool_files() -> Vec<FakeToolFile> {
    use AgentKind::*;
    use ToolFileKind::*;
    vec![
        tool_file("claude/CLAUDE.md", Claude, Instructions, "CLAUDE.md", "~/.claude/CLAUDE.md",
            Some("# Rules for every project\n\n## Working with me\n- Be brief. Say what you ran.\n- When a choice is not obvious, say why in a sentence.\n\n## Code\n- Write a failing test before a fix.\n- Follow the names already used in the file.\n- No new dependency without asking.\n\n## Git\n- Conventional commits: feat, fix, chore, docs.\n- Never push to main.\n"), None),
        tool_file("codex/AGENTS.md", Codex, Instructions, "AGENTS.md", "~/.codex/AGENTS.md", None, None),
        tool_file("claude/agents/reviewer.md", Claude, Agent, "reviewer", "~/.claude/agents/reviewer.md",
            Some("---\nname: reviewer\ndescription: Reviews a diff for bugs and missing tests\n---\nRead the diff. Report only what is wrong and why.\n"), None),
        tool_file("claude/agents/test-writer.md", Claude, Agent, "test-writer", "~/.claude/agents/test-writer.md",
            Some("---\nname: test-writer\ndescription: Writes the failing test first\n---\nWrite one focused test, run it, and show that it fails.\n"), None),
        tool_file("claude/commands/ship.md", Claude, Command, "ship", "~/.claude/commands/ship.md",
            Some("Run the checks, commit with a conventional message, and open a pull request.\n"), None),
        tool_file("claude/commands/legacy.md", Claude, Command, "legacy", "~/.claude/commands/legacy.md",
            None, Some("This file is not UTF-8 text, so it cannot be shown or saved here.")),
        tool_file("claude/settings.json", Claude, Settings, "settings.json", "~/.claude/settings.json",
            Some("{\n  \"model\": \"opus\",\n  \"permissions\": {\n    \"allow\": [\"Bash(git status)\"]\n  }\n}\n"), None),
        tool_file("codex/config.toml", Codex, Settings, "config.toml", "~/.codex/config.toml",
            Some("model = \"gpt-5-codex\"\napproval_policy = \"on-request\"\n"), None),
    ]
}

/// One day of usage of an agent deleted before the upgrade.
pub fn deleted_agent_entry(day: NaiveDate, session: &str, n: usize) -> UsageEntry {
    UsageEntry {
        day,
        session_id: session.into(),
        model: None,
        usage: TokenUsage {
            input_tokens: 40_000 * (n as u64 + 1),
            output_tokens: 10_000,
            cache_read_tokens: 0,
            cache_write_tokens: 0,
            estimated_cost_usd: 1.5 * (n as f64 + 1.0),
            unpriced_models: vec![],
        },
    }
}

/// A session whose name, tool and state Core no longer knows.
pub fn deleted_agent_session(id: &str) -> UsageSession {
    UsageSession {
        id: id.into(),
        name: None,
        agent: None,
        repo: None,
        state: UsageState::Deleted,
        created_at: None,
        ended_at: None,
        worked_seconds: None,
        waited_seconds: None,
        approvals_allowed: 0,
        approvals_denied: 0,
        pull_request: false,
    }
}
