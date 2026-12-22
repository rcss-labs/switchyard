//! The Machine screen's numbers, worked out from `machine.status`: four series (whole computer, all
//! agents, the chosen agent), their scale, what a pointer on a graph reads, the agents table, the gauges
//! and the facts of the day. No GTK and no I/O.
//!
//! A figure Core does not report is None and reads "Not available". It is never zero and never
//! estimated: a total made from parts is only given when every part is known.

use crate::usage::{nice_ceiling, NOT_AVAILABLE};
use crate::viewmodel::state_label;
use chrono::{DateTime, Utc};
use std::collections::BTreeMap;
use switchyard_proto::*;

/// Core samples every ten seconds; the screen asks again at the same pace, and only while it is shown.
pub const POLL_SECONDS: u32 = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Resource {
    Processor,
    Memory,
    Disk,
    Network,
}

impl Resource {
    pub const ALL: [Resource; 4] = [
        Resource::Processor,
        Resource::Memory,
        Resource::Disk,
        Resource::Network,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Resource::Processor => "Processor",
            Resource::Memory => "Memory",
            Resource::Disk => "Disk",
            Resource::Network => "Network",
        }
    }

    pub fn pick(self, load: &Load) -> Option<f64> {
        match self {
            Resource::Processor => load.cpu_percent,
            Resource::Memory => load.memory_bytes.map(|b| b as f64),
            Resource::Disk => load.disk_bytes_per_second,
            Resource::Network => load.network_bytes_per_second,
        }
    }
}

/// The two periods Core can answer.
pub fn period_label(period: MachinePeriod) -> &'static str {
    match period {
        MachinePeriod::Hour => "Last hour",
        MachinePeriod::Day => "Today",
    }
}

pub fn period_name(period: MachinePeriod) -> &'static str {
    match period {
        MachinePeriod::Hour => "hour",
        MachinePeriod::Day => "day",
    }
}

pub fn period_from_name(name: &str) -> Option<MachinePeriod> {
    [MachinePeriod::Hour, MachinePeriod::Day]
        .into_iter()
        .find(|p| period_name(*p) == name)
}

/// What the period covers, for a heading or a spoken description.
pub fn period_phrase(period: MachinePeriod) -> &'static str {
    match period {
        MachinePeriod::Hour => "the last hour",
        MachinePeriod::Day => "the last 24 hours",
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Series {
    pub times: Vec<DateTime<Utc>>,
    /// The whole computer.
    pub total: Vec<Option<f64>>,
    /// Every agent on this computer together.
    pub agents: Vec<Option<f64>>,
    /// The chosen agent.
    pub selected: Vec<Option<f64>>,
}

impl Series {
    pub fn len(&self) -> usize {
        self.times.len()
    }
    pub fn is_empty(&self) -> bool {
        self.times.is_empty()
    }
}

pub fn series(status: &MachineStatus, resource: Resource, selected: Option<&str>) -> Series {
    let mut out = Series {
        times: vec![],
        total: vec![],
        agents: vec![],
        selected: vec![],
    };
    for point in &status.history {
        out.times.push(point.at);
        out.total.push(resource.pick(&point.total));
        // The agents' sum is only as good as its parts: one unknown part makes it unknown.
        let parts: Vec<Option<f64>> = point
            .sessions
            .values()
            .map(|load| resource.pick(load))
            .collect();
        out.agents.push(if parts.iter().all(Option::is_some) {
            Some(parts.into_iter().flatten().sum())
        } else {
            None
        });
        out.selected.push(
            selected
                .and_then(|id| point.sessions.get(id))
                .and_then(|load| resource.pick(load)),
        );
    }
    out
}

/// The top of a graph and its grid lines (bottom, middle, top).
pub fn scale(resource: Resource, series: &Series) -> (f64, [f64; 3]) {
    let top = match resource {
        Resource::Processor => 100.0,
        _ => {
            let highest = series
                .total
                .iter()
                .chain(&series.agents)
                .flatten()
                .copied()
                .fold(0.0, f64::max);
            nice_ceiling(highest * 1.15)
        }
    };
    (top, [0.0, top / 2.0, top])
}

fn decimal(value: f64, unit: &str) -> String {
    format!("{value:.1} {unit}")
}

pub fn format_bytes(bytes: f64) -> String {
    if bytes >= 1e9 {
        decimal(bytes / 1e9, "GB")
    } else if bytes >= 1e6 {
        decimal(bytes / 1e6, "MB")
    } else if bytes >= 1e3 {
        decimal(bytes / 1e3, "KB")
    } else {
        format!("{} B", bytes.round() as u64)
    }
}

pub fn format_rate(bytes_per_second: f64) -> String {
    format!("{}/s", format_bytes(bytes_per_second))
}

/// A value as the screen shows it: "47%", "24.5 GB", "2.4 MB/s"; None is "Not available".
pub fn format_value(resource: Resource, value: Option<f64>) -> String {
    let Some(value) = value else {
        return NOT_AVAILABLE.into();
    };
    match resource {
        Resource::Processor => format!("{}%", value.round() as i64),
        Resource::Memory => format_bytes(value),
        Resource::Disk | Resource::Network => format_rate(value),
    }
}

/// The short form of a grid line: "50%", "20 GB", "2 MB/s".
pub fn format_axis(resource: Resource, value: f64) -> String {
    let trimmed = |v: f64, unit: &str| {
        if (v - v.round()).abs() < 0.05 {
            format!("{} {unit}", v.round() as i64)
        } else {
            format!("{v:.1} {unit}")
        }
    };
    match resource {
        Resource::Processor => format!("{}%", value.round() as i64),
        Resource::Memory | Resource::Disk | Resource::Network => {
            let (divisor, unit) = if value >= 1e9 {
                (1e9, "GB")
            } else if value >= 1e6 {
                (1e6, "MB")
            } else if value >= 1e3 {
                (1e3, "KB")
            } else {
                (1.0, "B")
            };
            let suffix = if resource == Resource::Memory {
                ""
            } else {
                "/s"
            };
            trimmed(value / divisor, &format!("{unit}{suffix}"))
        }
    }
}

/// The sample under a pointer at `fraction` (0 to 1) of the graph's width.
pub fn point_at(count: usize, fraction: f64) -> Option<usize> {
    if count == 0 || !(0.0..=1.0).contains(&fraction) {
        return None;
    }
    Some((fraction * (count - 1) as f64).round() as usize)
}

/// What the header of a graph shows: the newest sample, or the one under the pointer.
#[derive(Debug, Clone, PartialEq)]
pub struct Readout {
    pub index: usize,
    pub at: DateTime<Utc>,
    pub total: Option<f64>,
    pub agents: Option<f64>,
    pub selected: Option<f64>,
}

pub fn readout(series: &Series, hover: Option<usize>) -> Option<Readout> {
    let index = hover.or(series.len().checked_sub(1))?;
    if index >= series.len() {
        return None;
    }
    Some(Readout {
        index,
        at: series.times[index],
        total: series.total[index],
        agents: series.agents[index],
        selected: series.selected[index],
    })
}

/// A spoken description of a graph, with the values in words.
pub fn describe(
    resource: Resource,
    period: MachinePeriod,
    series: &Series,
    selected_name: Option<&str>,
) -> String {
    let Some(now) = readout(series, None) else {
        return format!(
            "{}: collecting data, nothing to show yet.",
            resource.label()
        );
    };
    let known: Vec<f64> = series.total.iter().flatten().copied().collect();
    let range = if known.is_empty() {
        String::new()
    } else {
        let low = known.iter().copied().fold(f64::MAX, f64::min);
        let high = known.iter().copied().fold(0.0, f64::max);
        format!(
            " Over {} it ranged from {} to {}.",
            period_phrase(period),
            format_value(resource, Some(low)),
            format_value(resource, Some(high))
        )
    };
    let mut text = format!(
        "{}, {}. Now: whole computer {}, all agents {}",
        resource.label(),
        period_label(period).to_lowercase(),
        format_value(resource, now.total),
        format_value(resource, now.agents),
    );
    if let Some(name) = selected_name {
        text.push_str(&format!(
            ", {name} {}",
            format_value(resource, now.selected)
        ));
    }
    text.push('.');
    text.push_str(&range);
    text
}

#[derive(Debug, Clone, PartialEq)]
pub struct SessionLine {
    pub id: String,
    pub name: String,
    pub state: Option<SessionState>,
    pub state_text: String,
    pub cpu_history: Vec<Option<f64>>,
    pub cpu_now: Option<f64>,
    pub memory_now: Option<f64>,
    pub disk_now: Option<f64>,
    pub folder_bytes: Option<u64>,
    /// Running containers that belong to the agent.
    pub containers: usize,
}

/// The agents on this computer, heaviest processor first; an agent whose figure is unknown comes last.
pub fn session_lines(
    status: &MachineStatus,
    agents: &BTreeMap<String, Session>,
) -> Vec<SessionLine> {
    let mut lines: Vec<SessionLine> = status
        .sessions
        .iter()
        .map(|machine_session| {
            let id = machine_session.session_id.as_str();
            let agent = agents.get(id);
            let latest = status.history.last().and_then(|p| p.sessions.get(id));
            SessionLine {
                id: id.to_string(),
                name: agent
                    .map(|a| a.name.clone())
                    .unwrap_or_else(|| id.to_string()),
                state: agent.map(|a| a.state),
                state_text: agent
                    .map(|a| state_label(a.state).to_string())
                    .unwrap_or_else(|| NOT_AVAILABLE.into()),
                cpu_history: status
                    .history
                    .iter()
                    .map(|p| p.sessions.get(id).and_then(|l| l.cpu_percent))
                    .collect(),
                cpu_now: latest.and_then(|l| l.cpu_percent),
                memory_now: latest.and_then(|l| l.memory_bytes).map(|b| b as f64),
                disk_now: latest.and_then(|l| l.disk_bytes_per_second),
                folder_bytes: machine_session.folder_bytes,
                containers: crate::containers::containers_of(status.docker.as_ref(), id).len(),
            }
        })
        .collect();
    lines.sort_by(|a, b| match (a.cpu_now, b.cpu_now) {
        (Some(x), Some(y)) => y.partial_cmp(&x).unwrap_or(std::cmp::Ordering::Equal),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => a.name.cmp(&b.name),
    });
    lines
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Column {
    Agent,
    State,
    Graph,
    Now,
    Memory,
    Disk,
    /// How many containers the agent has; only while Core reports Docker.
    Containers,
    Folder,
}

/// Table columns that fit `width` pixels, so the table never scrolls sideways. The folder size goes first,
/// then disk, state, memory and the containers; the agent, its graph and the current processor share stay.
pub fn columns_for_width(width: i32, with_containers: bool) -> Vec<Column> {
    use Column::*;
    let keep = match width {
        w if w >= 990 && with_containers => 8,
        w if w >= 900 => 7,
        w if w >= 790 => 6,
        w if w >= 680 => 5,
        w if w >= 550 => 4,
        _ => 3,
    };
    let mut columns = vec![Agent, State, Graph, Now, Memory, Disk];
    if with_containers {
        columns.push(Containers);
    }
    columns.push(Folder);
    for drop in [Folder, Disk, State, Memory, Containers] {
        if columns.len() <= keep {
            break;
        }
        columns.retain(|c| *c != drop);
    }
    columns
}

/// Keeps the chosen agent while it is still listed, otherwise takes the first one.
pub fn default_selection(lines: &[SessionLine], current: Option<&str>) -> Option<String> {
    current
        .filter(|id| lines.iter().any(|l| l.id == *id))
        .map(str::to_string)
        .or_else(|| lines.first().map(|l| l.id.clone()))
}

#[derive(Debug, Clone, PartialEq)]
pub struct Gauge {
    pub resource: Resource,
    /// Share of the whole computer, 0 to 1; None when it cannot be told.
    pub fraction: Option<f64>,
    pub value_text: String,
    pub percent_text: String,
}

/// One round gauge per resource for the chosen agent: its share of the whole computer.
pub fn gauges(status: &MachineStatus, session_id: &str) -> Vec<Gauge> {
    let latest = status.history.last();
    let own = latest.and_then(|p| p.sessions.get(session_id));
    Resource::ALL
        .into_iter()
        .map(|resource| {
            let value = own.and_then(|l| resource.pick(l));
            let fraction = value.and_then(|v| match resource {
                Resource::Processor => Some(v / 100.0),
                Resource::Memory if status.memory_total_bytes > 0 => {
                    Some(v / status.memory_total_bytes as f64)
                }
                Resource::Disk | Resource::Network => {
                    let whole = latest.and_then(|p| resource.pick(&p.total))?;
                    (whole > 0.0).then(|| v / whole)
                }
                _ => None,
            });
            let fraction = fraction.map(|f| f.clamp(0.0, 1.0));
            Gauge {
                resource,
                fraction,
                value_text: format_value(resource, value),
                percent_text: fraction
                    .map(|f| format!("{}%", (f * 100.0).round() as i64))
                    .unwrap_or_else(|| "n/a".into()),
            }
        })
        .collect()
}

/// One plain sentence about what the chosen agent does to the computer, or None when its processor
/// figure is unknown.
pub fn effect_sentence(status: &MachineStatus, session_id: &str) -> Option<String> {
    let latest = status.history.last()?;
    let own = latest.sessions.get(session_id)?;
    let cpu = own.cpu_percent?;
    let others_known = latest
        .sessions
        .iter()
        .filter(|(id, _)| id.as_str() != session_id)
        .all(|(_, l)| l.cpu_percent.is_some());
    let heaviest = others_known
        && latest
            .sessions
            .iter()
            .filter(|(id, _)| id.as_str() != session_id)
            .all(|(_, l)| l.cpu_percent.unwrap_or(0.0) <= cpu);
    if cpu < 1.5 {
        return Some(match own.memory_bytes {
            Some(bytes) if bytes > 0 => format!(
                "Idle at the moment, but it still holds {} of memory.",
                format_bytes(bytes as f64)
            ),
            _ => "Almost no effect on this computer.".into(),
        });
    }
    let total = latest.total.cpu_percent;
    Some(match (heaviest, total) {
        (true, Some(total)) if latest.sessions.len() > 1 => format!(
            "The heaviest agent now. Without it the processor would be at {}%.",
            (total - cpu).max(0.0).round() as i64
        ),
        _ => format!("It adds {}% to the processor.", cpu.round() as i64),
    })
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProcessLine {
    pub name: String,
    pub detail: String,
    pub cpu_text: String,
}

/// The chosen agent's processes, heaviest first as Core sends them.
pub fn process_lines(status: &MachineStatus, session_id: &str) -> Vec<ProcessLine> {
    status
        .sessions
        .iter()
        .find(|s| s.session_id == session_id)
        .map(|s| {
            s.processes
                .iter()
                .map(|p| ProcessLine {
                    name: p.name.clone(),
                    detail: format!(
                        "{} - {}",
                        if p.count == 1 {
                            "1 process".to_string()
                        } else {
                            format!("{} processes", p.count)
                        },
                        format_bytes(p.memory_bytes as f64)
                    ),
                    cpu_text: format!("{}%", p.cpu_percent.round() as i64),
                })
                .collect()
        })
        .unwrap_or_default()
}

pub fn process_count(status: &MachineStatus, session_id: &str) -> Option<u32> {
    status
        .sessions
        .iter()
        .find(|s| s.session_id == session_id)
        .map(|s| s.process_count)
}

/// "This computer today": label and value pairs. `time` renders the busiest moment in local time.
pub fn today_facts(
    status: &MachineStatus,
    time: impl Fn(DateTime<Utc>) -> String,
) -> Vec<(String, String)> {
    let free = (
        "Free disk space".to_string(),
        status
            .disk_free_bytes
            .map(|b| format_bytes(b as f64))
            .unwrap_or_else(|| NOT_AVAILABLE.into()),
    );
    match &status.today {
        Some(day) => vec![
            (
                "Busiest minute".into(),
                format!(
                    "{}, {}%",
                    time(day.busiest_at),
                    day.busiest_cpu_percent.round() as i64
                ),
            ),
            (
                "Most memory in use".into(),
                format_bytes(day.peak_memory_bytes as f64),
            ),
            (
                "Written to disk by agents".into(),
                day.agents_written_bytes
                    .map(|b| format_bytes(b as f64))
                    .unwrap_or_else(|| NOT_AVAILABLE.into()),
            ),
            free,
        ],
        None => vec![
            ("Busiest minute".into(), NOT_AVAILABLE.into()),
            ("Most memory in use".into(), NOT_AVAILABLE.into()),
            ("Written to disk by agents".into(), NOT_AVAILABLE.into()),
            free,
        ],
    }
}

/// Why the graphs are empty, in words, or None when there is something to draw.
pub fn collecting_message(status: &MachineStatus) -> Option<&'static str> {
    status
        .history
        .is_empty()
        .then_some("Collecting data. The first sample arrives within ten seconds, and the graphs fill in as Core keeps measuring.")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::sample_machine;
    use chrono::TimeZone;

    fn status() -> MachineStatus {
        sample_machine(
            MachinePeriod::Hour,
            Utc.with_ymd_and_hms(2026, 12, 22, 12, 0, 0).unwrap(),
        )
    }

    fn agents() -> BTreeMap<String, Session> {
        crate::testing::sample_data()
            .sessions
            .into_iter()
            .map(|s| (s.id.clone(), s))
            .collect()
    }

    fn load(cpu: Option<f64>) -> Load {
        Load {
            cpu_percent: cpu,
            ..Load::default()
        }
    }

    fn one_point(total: Option<f64>, sessions: &[(&str, Option<f64>)]) -> MachineStatus {
        let mut s = status();
        s.history = vec![MachinePoint {
            at: Utc.with_ymd_and_hms(2026, 12, 22, 12, 0, 0).unwrap(),
            total: load(total),
            sessions: sessions
                .iter()
                .map(|(id, cpu)| (id.to_string(), load(*cpu)))
                .collect(),
        }];
        s.sessions = sessions
            .iter()
            .map(|(id, _)| MachineSession {
                session_id: id.to_string(),
                processes: vec![],
                process_count: 1,
                folder_bytes: None,
            })
            .collect();
        s
    }

    #[test]
    fn the_series_carry_the_whole_computer_all_agents_and_the_chosen_agent() {
        let s = status();
        let r = series(&s, Resource::Processor, Some("ag-certs"));
        assert_eq!(r.len(), s.history.len());
        let last = s.history.last().unwrap();
        assert_eq!(r.total.last().unwrap(), &last.total.cpu_percent);
        let sum: f64 = last.sessions.values().filter_map(|l| l.cpu_percent).sum();
        assert!((r.agents.last().unwrap().unwrap() - sum).abs() < 1e-9);
        assert_eq!(
            r.selected.last().unwrap(),
            &last.sessions["ag-certs"].cpu_percent
        );
    }

    #[test]
    fn a_sum_of_agents_with_an_unknown_part_is_unknown_not_a_smaller_number() {
        let s = status();
        // The sample's last agent hides its disk counters.
        let r = series(&s, Resource::Disk, None);
        assert_eq!(*r.agents.last().unwrap(), None);
        assert!(r.total.last().unwrap().is_some());
        let r = series(&s, Resource::Processor, None);
        assert!(r.agents.last().unwrap().is_some());
    }

    #[test]
    fn an_agent_that_is_not_in_a_sample_has_no_value_there() {
        let s = status();
        let r = series(&s, Resource::Processor, Some("not-an-agent"));
        assert!(r.selected.iter().all(Option::is_none));
    }

    #[test]
    fn the_processor_graph_always_spans_zero_to_a_hundred_and_the_others_fit_their_data() {
        let s = status();
        let cpu = series(&s, Resource::Processor, None);
        assert_eq!(
            scale(Resource::Processor, &cpu),
            (100.0, [0.0, 50.0, 100.0])
        );
        let memory = series(&s, Resource::Memory, None);
        let (top, ticks) = scale(Resource::Memory, &memory);
        let highest = memory.total.iter().flatten().copied().fold(0.0, f64::max);
        assert!(top >= highest && top < highest * 3.0);
        assert_eq!(ticks[2], top);
        assert_eq!(ticks[1], top / 2.0);
    }

    #[test]
    fn values_read_in_units_and_a_missing_one_says_not_available() {
        assert_eq!(format_value(Resource::Processor, Some(47.2)), "47%");
        assert_eq!(format_value(Resource::Memory, Some(24.5e9)), "24.5 GB");
        assert_eq!(format_value(Resource::Disk, Some(21.0e6)), "21.0 MB/s");
        assert_eq!(format_value(Resource::Network, Some(0.0)), "0 B/s");
        assert_eq!(format_value(Resource::Disk, None), "Not available");
        assert_eq!(format_axis(Resource::Processor, 50.0), "50%");
        assert_eq!(format_axis(Resource::Memory, 20e9), "20 GB");
        assert_eq!(format_axis(Resource::Network, 2.5e6), "2.5 MB/s");
    }

    #[test]
    fn a_pointer_finds_the_nearest_sample() {
        assert_eq!(point_at(100, 0.0), Some(0));
        assert_eq!(point_at(100, 1.0), Some(99));
        assert_eq!(point_at(100, 0.5), Some(50));
        assert_eq!(point_at(1, 0.7), Some(0));
        assert_eq!(point_at(0, 0.5), None);
        assert_eq!(point_at(10, 1.2), None);
    }

    #[test]
    fn the_readout_is_the_newest_sample_until_a_pointer_picks_another() {
        let s = status();
        let r = series(&s, Resource::Processor, Some("ag-certs"));
        let newest = readout(&r, None).unwrap();
        assert_eq!(newest.index, r.len() - 1);
        let earlier = readout(&r, Some(10)).unwrap();
        assert_eq!(earlier.at, s.history[10].at);
        assert_eq!(earlier.total, s.history[10].total.cpu_percent);
        assert_eq!(readout(&r, Some(10_000)), None);
        let empty = series(
            &MachineStatus {
                history: vec![],
                ..s
            },
            Resource::Memory,
            None,
        );
        assert_eq!(readout(&empty, None), None);
    }

    #[test]
    fn the_description_gives_the_values_in_words() {
        let s = status();
        let r = series(&s, Resource::Processor, Some("ag-certs"));
        let text = describe(
            Resource::Processor,
            MachinePeriod::Hour,
            &r,
            Some("Rotate certs"),
        );
        assert!(text.starts_with("Processor, last hour."));
        assert!(text.contains("whole computer") && text.contains("all agents"));
        assert!(text.contains("Rotate certs") && text.contains('%'));
        assert!(text.contains("ranged from"));
        let empty = series(
            &MachineStatus {
                history: vec![],
                ..s
            },
            Resource::Memory,
            None,
        );
        assert!(describe(Resource::Memory, MachinePeriod::Day, &empty, None)
            .contains("collecting data"));
    }

    #[test]
    fn the_table_lists_the_heaviest_agent_first_with_the_name_and_state_from_the_agents() {
        let lines = session_lines(&status(), &agents());
        assert!(lines.len() >= 3);
        assert_eq!(lines[0].id, "ag-certs");
        assert_eq!(lines[0].name, "Rotate Jenkins agent certs");
        assert_eq!(lines[0].state_text, "Running");
        let cpus: Vec<f64> = lines.iter().filter_map(|l| l.cpu_now).collect();
        assert!(cpus.windows(2).all(|w| w[0] >= w[1]));
        assert_eq!(lines[0].cpu_history.len(), status().history.len());
    }

    #[test]
    fn an_agent_with_no_processor_figure_goes_last_and_its_folder_may_be_unknown() {
        let s = one_point(Some(30.0), &[("a", None), ("b", Some(2.0))]);
        let lines = session_lines(&s, &BTreeMap::new());
        assert_eq!(lines[0].id, "b");
        assert_eq!(lines[1].cpu_now, None);
        assert_eq!(lines[1].state_text, "Not available");
    }

    #[test]
    fn the_chosen_agent_stays_while_listed_and_otherwise_the_first_is_taken() {
        let lines = session_lines(&status(), &agents());
        assert_eq!(
            default_selection(&lines, Some("ag-docdb")).as_deref(),
            Some("ag-docdb")
        );
        assert_eq!(
            default_selection(&lines, Some("gone")).as_deref(),
            Some("ag-certs")
        );
        assert_eq!(default_selection(&lines, None).as_deref(), Some("ag-certs"));
        assert_eq!(default_selection(&[], Some("x")), None);
    }

    #[test]
    fn gauges_are_the_share_of_the_whole_computer_and_unknown_ones_have_no_fill() {
        let s = status();
        let g = gauges(&s, "ag-flaky");
        assert_eq!(g.len(), 4);
        let disk = g.iter().find(|g| g.resource == Resource::Disk).unwrap();
        assert_eq!(disk.fraction, None);
        assert_eq!(disk.value_text, "Not available");
        assert_eq!(disk.percent_text, "n/a");
        let g = gauges(&s, "ag-certs");
        let cpu = &g[0];
        let now = s.history.last().unwrap().sessions["ag-certs"]
            .cpu_percent
            .unwrap();
        assert!((cpu.fraction.unwrap() - now / 100.0).abs() < 1e-9);
        let memory = &g[1];
        let bytes = s.history.last().unwrap().sessions["ag-certs"]
            .memory_bytes
            .unwrap() as f64;
        assert!((memory.fraction.unwrap() - bytes / s.memory_total_bytes as f64).abs() < 1e-9);
        assert!(g
            .iter()
            .all(|g| g.fraction.is_none_or(|f| (0.0..=1.0).contains(&f))));
    }

    #[test]
    fn a_gauge_for_an_agent_that_is_not_sampled_has_nothing_to_show() {
        let g = gauges(&status(), "someone-else");
        assert!(g
            .iter()
            .all(|g| g.fraction.is_none() && g.value_text == "Not available"));
    }

    #[test]
    fn the_effect_sentence_says_what_the_heaviest_light_and_idle_agents_do() {
        let s = one_point(
            Some(47.0),
            &[("a", Some(27.0)), ("b", Some(6.0)), ("c", Some(0.4))],
        );
        assert_eq!(
            effect_sentence(&s, "a").unwrap(),
            "The heaviest agent now. Without it the processor would be at 20%."
        );
        assert_eq!(
            effect_sentence(&s, "b").unwrap(),
            "It adds 6% to the processor."
        );
        assert!(
            effect_sentence(&s, "c")
                .unwrap()
                .starts_with("Almost no effect")
                || effect_sentence(&s, "c").unwrap().starts_with("Idle")
        );
        let unknown = one_point(Some(47.0), &[("a", None)]);
        assert_eq!(effect_sentence(&unknown, "a"), None);
    }

    #[test]
    fn an_unknown_neighbour_means_no_claim_about_being_the_heaviest() {
        let s = one_point(Some(47.0), &[("a", Some(27.0)), ("b", None)]);
        assert_eq!(
            effect_sentence(&s, "a").unwrap(),
            "It adds 27% to the processor."
        );
    }

    #[test]
    fn processes_are_listed_as_core_sends_them() {
        let s = status();
        let lines = process_lines(&s, "ag-certs");
        assert_eq!(lines[0].name, "cargo test");
        assert_eq!(lines[0].cpu_text, "17%");
        assert!(lines[0].detail.starts_with("2 processes"));
        assert!(process_lines(&s, "nobody").is_empty());
        assert_eq!(process_count(&s, "ag-certs"), Some(9));
    }

    #[test]
    fn today_facts_say_not_available_for_what_core_does_not_know() {
        let s = status();
        let facts = today_facts(&s, |t| t.format("%H:%M").to_string());
        assert_eq!(facts[0].0, "Busiest minute");
        assert!(facts[0].1.contains("88%"));
        assert_eq!(
            facts.last().unwrap(),
            &("Free disk space".to_string(), "212.0 GB".to_string())
        );
        let mut bare = s.clone();
        bare.today = None;
        bare.disk_free_bytes = None;
        let facts = today_facts(&bare, |_| String::new());
        assert!(facts.iter().all(|(_, v)| v == "Not available"));
        let mut partial = s;
        partial.today.as_mut().unwrap().agents_written_bytes = None;
        let facts = today_facts(&partial, |_| String::new());
        assert_eq!(facts[2].1, "Not available");
    }

    #[test]
    fn a_core_that_has_just_started_says_it_is_collecting_data() {
        let mut s = status();
        assert!(collecting_message(&s).is_none());
        s.history.clear();
        assert!(collecting_message(&s)
            .unwrap()
            .starts_with("Collecting data"));
    }

    #[test]
    fn narrow_tables_keep_the_agent_its_graph_and_the_processor_share() {
        assert_eq!(columns_for_width(1400, false).len(), 7);
        for with_containers in [false, true] {
            for width in [300, 500, 600, 700, 800, 1000] {
                let c = columns_for_width(width, with_containers);
                assert!(
                    c.contains(&Column::Agent)
                        && c.contains(&Column::Graph)
                        && c.contains(&Column::Now)
                );
                assert!(c.len() >= columns_for_width(width - 40, with_containers).len());
            }
            assert!(!columns_for_width(600, with_containers).contains(&Column::Folder));
        }
    }

    #[test]
    fn the_containers_column_exists_only_with_docker_and_outlasts_the_disk_and_the_state() {
        assert!(!columns_for_width(1400, false).contains(&Column::Containers));
        assert_eq!(columns_for_width(1400, true).len(), 8);
        // The smallest window leaves the table about 680 pixels.
        let small = columns_for_width(680, true);
        assert!(small.contains(&Column::Containers));
        assert!(!small.contains(&Column::Disk) && !small.contains(&Column::State));
    }

    #[test]
    fn an_agent_line_counts_its_containers() {
        let mut s = status();
        s.docker = Some(crate::testing::sample_docker(s.history.len()));
        let lines = session_lines(&s, &BTreeMap::new());
        let count = |id: &str| lines.iter().find(|l| l.id == id).unwrap().containers;
        assert_eq!(
            (count("ag-flaky"), count("ag-docdb"), count("ag-scratch")),
            (3, 2, 0)
        );
        // An older Core has no Docker: no containers anywhere.
        s.docker = None;
        assert!(session_lines(&s, &BTreeMap::new())
            .iter()
            .all(|l| l.containers == 0));
    }

    #[test]
    fn periods_have_plain_names_and_round_trip() {
        assert_eq!(period_label(MachinePeriod::Hour), "Last hour");
        assert_eq!(period_label(MachinePeriod::Day), "Today");
        for p in [MachinePeriod::Hour, MachinePeriod::Day] {
            assert_eq!(period_from_name(period_name(p)), Some(p));
        }
    }
}
