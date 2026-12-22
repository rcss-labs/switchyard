//! Turns two readings of the counters into rates, shares and history. Knows nothing about the
//! platform: the caller hands it plain readings, so every case is testable with invented ones.
//!
//! Rules that keep the figures honest:
//! - rates are differences per process (pid plus start time), so a process that ended or
//!   appeared never produces a negative or an enormous figure;
//! - a process first seen counts only what it has done since the last sample if it started
//!   after that sample; an older one is counted from the next sample on;
//! - after a long gap (the laptop slept, Core was stopped) the baselines are reset and no
//!   point is made for the gap;
//! - a figure is `None` as soon as any process of the group hides it.

use super::history::History;
use super::probe::{NetCounter, ProcInfo, ProcUsage, Totals};
use chrono::{DateTime, Utc};
use std::collections::{BTreeMap, HashMap};
use std::time::{Duration, Instant};
use switchyard_proto::{
    Load, MachineDay, MachinePeriod, MachinePoint, MachineSession, ProcessGroup,
};

pub const MAX_GROUPS: usize = 8;

/// When the reading was taken: the monotonic clock for durations, the wall clock for labels and
/// for noticing a sleep, and the start of the owner's day.
#[derive(Debug, Clone, Copy)]
pub struct Tick {
    pub mono: Instant,
    pub wall: DateTime<Utc>,
    pub day_start: DateTime<Utc>,
}

pub struct Reading {
    pub totals: Totals,
    pub table: Vec<ProcInfo>,
    pub usage: HashMap<u32, ProcUsage>,
    /// Session id and every pid of its tree.
    pub sessions: Vec<(String, Vec<u32>)>,
}

type Key = (u32, u64);

#[derive(Clone, Copy)]
struct ProcState {
    usage: ProcUsage,
    net_rate: Option<f64>,
}

struct Previous {
    mono: Instant,
    wall: DateTime<Utc>,
    totals: Totals,
    procs: HashMap<Key, ProcState>,
}

#[derive(Clone, Copy, Default)]
struct ProcRate {
    cpu_percent: Option<f64>,
    memory: Option<u64>,
    disk_rate: Option<f64>,
    net_rate: Option<f64>,
    written: Option<u64>,
}

struct Today {
    since: DateTime<Utc>,
    day_start: DateTime<Utc>,
    busiest: Option<(DateTime<Utc>, f64)>,
    peak_memory: u64,
    written: u64,
    written_known: bool,
}

pub struct Sampler {
    interval: Duration,
    started_at: DateTime<Utc>,
    prev: Option<Previous>,
    history: History,
    today: Option<Today>,
    sessions: Vec<MachineSession>,
}

fn rate(delta: u64, seconds: f64) -> f64 {
    delta as f64 / seconds
}

impl Sampler {
    pub fn new(interval: Duration, started_at: DateTime<Utc>) -> Self {
        Self {
            interval,
            started_at,
            prev: None,
            history: History::default(),
            today: None,
            sessions: Vec::new(),
        }
    }

    pub fn interval_seconds(&self) -> u32 {
        self.interval.as_secs().max(1) as u32
    }

    pub fn history(&self, period: MachinePeriod) -> Vec<MachinePoint> {
        self.history.points(period)
    }

    pub fn sessions(&self) -> &[MachineSession] {
        &self.sessions
    }

    pub fn today(&self) -> Option<MachineDay> {
        let t = self.today.as_ref()?;
        let (busiest_at, busiest_cpu) = t.busiest?;
        Some(MachineDay {
            since: t.since,
            busiest_at,
            busiest_cpu_percent: busiest_cpu,
            peak_memory_bytes: t.peak_memory,
            agents_written_bytes: t.written_known.then_some(t.written),
        })
    }

    /// True when the time between two readings cannot be used for rates.
    fn is_gap(&self, prev: &Previous, tick: &Tick) -> bool {
        let Some(mono) = tick.mono.checked_duration_since(prev.mono) else {
            return true;
        };
        if mono < self.interval / 4 || mono > self.interval * 3 {
            return true;
        }
        // The monotonic clock stands still while the computer sleeps, the wall clock does not.
        let wall = (tick.wall - prev.wall).num_milliseconds() as f64 / 1000.0;
        wall < 0.0 || (wall - mono.as_secs_f64()).abs() > self.interval.as_secs_f64()
    }

    /// Takes a reading. Returns the new point, or `None` for the first reading and after a gap.
    pub fn ingest(&mut self, tick: Tick, reading: Reading) -> Option<MachinePoint> {
        let names: HashMap<u32, &ProcInfo> = reading.table.iter().map(|p| (p.pid, p)).collect();
        let mut procs: HashMap<Key, ProcState> = HashMap::new();
        for (pid, usage) in &reading.usage {
            if let Some(info) = names.get(pid) {
                procs.insert(
                    (*pid, info.start_unix_micros),
                    ProcState {
                        usage: *usage,
                        net_rate: None,
                    },
                );
            }
        }
        let prev = self.prev.take();
        let usable = prev.as_ref().filter(|p| !self.is_gap(p, &tick));
        let Some(prev) = usable else {
            self.sessions = Vec::new();
            self.prev = Some(Previous {
                mono: tick.mono,
                wall: tick.wall,
                totals: reading.totals,
                procs,
            });
            return None;
        };
        let seconds = tick.mono.duration_since(prev.mono).as_secs_f64().max(0.001);
        let cores = f64::from(reading.totals.cores.max(1));

        let mut rates: HashMap<u32, ProcRate> = HashMap::new();
        for (pid, usage) in &reading.usage {
            let Some(info) = names.get(pid) else { continue };
            let key = (*pid, info.start_unix_micros);
            let before = prev.procs.get(&key);
            // started after the previous sample: everything it has done is new
            let young = before.is_none()
                && info.start_unix_micros as i64 >= prev.wall.timestamp_micros() - 1_000_000;
            let base = |now: Option<u64>, was: Option<u64>| -> Option<u64> {
                let now = now?;
                match before {
                    Some(_) => was.map(|w| now.saturating_sub(w)),
                    None if young => Some(now),
                    None => Some(0),
                }
            };
            let cpu_delta = base(usage.cpu_nanos, before.and_then(|b| b.usage.cpu_nanos));
            let disk_delta = base(usage.disk_bytes, before.and_then(|b| b.usage.disk_bytes));
            let written = base(
                usage.disk_written_bytes,
                before.and_then(|b| b.usage.disk_written_bytes),
            );
            let net_rate = net_rate_of(usage.network, before, young, seconds);
            if let Some(state) = procs.get_mut(&key) {
                state.net_rate = net_rate;
            }
            rates.insert(
                *pid,
                ProcRate {
                    cpu_percent: cpu_delta
                        .map(|d| (d as f64 / 1e9 / seconds / cores * 100.0).clamp(0.0, 100.0)),
                    memory: usage.memory_bytes,
                    disk_rate: disk_delta.map(|d| rate(d, seconds)),
                    net_rate,
                    written,
                },
            );
        }

        let total = Load {
            cpu_percent: cpu_share(&prev.totals, &reading.totals),
            // 0 means the system did not say
            memory_bytes: Some(reading.totals.memory_used).filter(|m| *m > 0),
            disk_bytes_per_second: counter_rate(
                prev.totals.disk_bytes,
                reading.totals.disk_bytes,
                seconds,
            ),
            network_bytes_per_second: counter_rate(
                prev.totals.network_bytes,
                reading.totals.network_bytes,
                seconds,
            ),
        };

        let mut session_loads = BTreeMap::new();
        let mut summaries = Vec::new();
        let mut written_sum = 0u64;
        let mut written_known = true;
        for (id, pids) in &reading.sessions {
            let live: Vec<u32> = pids
                .iter()
                .copied()
                .filter(|p| rates.contains_key(p))
                .collect();
            if live.is_empty() {
                continue;
            }
            let rows: Vec<&ProcRate> = live.iter().map(|p| &rates[p]).collect();
            session_loads.insert(
                id.clone(),
                Load {
                    cpu_percent: sum_f(rows.iter().map(|r| r.cpu_percent))
                        .map(|v| v.clamp(0.0, 100.0)),
                    memory_bytes: rows.iter().map(|r| r.memory).sum::<Option<u64>>(),
                    disk_bytes_per_second: sum_f(rows.iter().map(|r| r.disk_rate)),
                    network_bytes_per_second: sum_f(rows.iter().map(|r| r.net_rate)),
                },
            );
            for r in &rows {
                match r.written {
                    Some(w) => written_sum += w,
                    None => written_known = false,
                }
            }
            summaries.push(MachineSession {
                session_id: id.clone(),
                processes: groups(&live, &names, &rates),
                process_count: live.len() as u32,
                folder_bytes: None,
            });
        }

        let point = MachinePoint {
            at: tick.wall,
            total,
            sessions: session_loads,
        };
        self.update_today(&tick, &point, written_sum, written_known);
        self.history.push(point.clone());
        self.sessions = summaries;
        self.prev = Some(Previous {
            mono: tick.mono,
            wall: tick.wall,
            totals: reading.totals,
            procs,
        });
        Some(point)
    }

    fn update_today(&mut self, tick: &Tick, point: &MachinePoint, written: u64, known: bool) {
        let fresh = self
            .today
            .as_ref()
            .is_none_or(|t| t.day_start != tick.day_start);
        if fresh {
            self.today = Some(Today {
                since: tick.day_start.max(self.started_at),
                day_start: tick.day_start,
                busiest: None,
                peak_memory: 0,
                written: 0,
                written_known: true,
            });
        }
        let t = self.today.as_mut().expect("set above");
        if let Some(cpu) = point.total.cpu_percent {
            if t.busiest.is_none_or(|(_, best)| cpu > best) {
                t.busiest = Some((point.at, cpu));
            }
        }
        if let Some(m) = point.total.memory_bytes {
            t.peak_memory = t.peak_memory.max(m);
        }
        t.written += written;
        t.written_known &= known;
    }
}

fn sum_f(values: impl Iterator<Item = Option<f64>>) -> Option<f64> {
    values.sum::<Option<f64>>()
}

fn cpu_share(prev: &Totals, now: &Totals) -> Option<f64> {
    let total = now.cpu_total_ticks.checked_sub(prev.cpu_total_ticks)?;
    let busy = now.cpu_busy_ticks.checked_sub(prev.cpu_busy_ticks)?;
    (total > 0).then(|| (busy as f64 / total as f64 * 100.0).clamp(0.0, 100.0))
}

/// A counter that went down (an interface or disk went away) gives no rate, not a negative one.
fn counter_rate(prev: Option<u64>, now: Option<u64>, seconds: f64) -> Option<f64> {
    Some(rate(now?.checked_sub(prev?)?, seconds))
}

/// The network counter of a process is read on its own clock (nettop is seconds late), so its
/// rate is the difference between its own two readings. Until a newer reading arrives the
/// previous rate stands.
fn net_rate_of(
    now: Option<NetCounter>,
    before: Option<&ProcState>,
    young: bool,
    window: f64,
) -> Option<f64> {
    let now = now?;
    match before {
        Some(b) => match b.usage.network {
            Some(was) if now.at > was.at => Some(rate(
                now.bytes.saturating_sub(was.bytes),
                now.at.duration_since(was.at).as_secs_f64(),
            )),
            Some(_) => b.net_rate,
            None => None,
        },
        // all the traffic of a young process is new
        None if young => Some(rate(now.bytes, window)),
        None => Some(0.0),
    }
}

fn groups(
    pids: &[u32],
    names: &HashMap<u32, &ProcInfo>,
    rates: &HashMap<u32, ProcRate>,
) -> Vec<ProcessGroup> {
    let mut by_name: BTreeMap<&str, ProcessGroup> = BTreeMap::new();
    for pid in pids {
        let (Some(info), Some(r)) = (names.get(pid), rates.get(pid)) else {
            continue;
        };
        let g = by_name.entry(info.name.as_str()).or_insert(ProcessGroup {
            name: info.name.clone(),
            count: 0,
            cpu_percent: 0.0,
            memory_bytes: 0,
        });
        g.count += 1;
        g.cpu_percent += r.cpu_percent.unwrap_or(0.0);
        g.memory_bytes += r.memory.unwrap_or(0);
    }
    let mut out: Vec<ProcessGroup> = by_name.into_values().collect();
    out.sort_by(|a, b| {
        b.cpu_percent
            .total_cmp(&a.cpu_percent)
            .then(b.memory_bytes.cmp(&a.memory_bytes))
            .then(a.name.cmp(&b.name))
    });
    out.truncate(MAX_GROUPS);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const GB: u64 = 1_000_000_000;

    struct Clock {
        mono: Instant,
        wall: DateTime<Utc>,
    }

    impl Clock {
        fn new() -> Self {
            Self {
                mono: Instant::now(),
                wall: DateTime::from_timestamp(1_800_000_000, 0).unwrap(),
            }
        }
        /// `secs` after the start; the wall clock follows unless `sleep` seconds were slept.
        fn at(&self, secs: u64, slept: u64) -> Tick {
            Tick {
                mono: self.mono + Duration::from_secs(secs),
                wall: self.wall + chrono::Duration::seconds((secs + slept) as i64),
                day_start: self.wall - chrono::Duration::hours(3),
            }
        }
        fn micros(&self, secs: i64) -> u64 {
            ((self.wall.timestamp() + secs) * 1_000_000) as u64
        }
    }

    fn info(c: &Clock, pid: u32, ppid: u32, start_secs: i64, name: &str) -> ProcInfo {
        ProcInfo {
            pid,
            ppid,
            start_unix_micros: c.micros(start_secs),
            name: name.into(),
        }
    }

    fn usage(cpu_secs: f64, mem: u64, disk: u64) -> ProcUsage {
        ProcUsage {
            cpu_nanos: Some((cpu_secs * 1e9) as u64),
            memory_bytes: Some(mem),
            disk_bytes: Some(disk),
            disk_written_bytes: Some(disk / 2),
            network: None,
        }
    }

    fn totals(busy: u64, total: u64, disk: u64) -> Totals {
        Totals {
            cores: 4,
            cpu_busy_ticks: busy,
            cpu_total_ticks: total,
            memory_used: 8 * GB,
            memory_total: 16 * GB,
            disk_bytes: Some(disk),
            network_bytes: Some(disk),
        }
    }

    fn reading(t: Totals, procs: &[(ProcInfo, ProcUsage)], session_pids: &[u32]) -> Reading {
        Reading {
            totals: t,
            table: procs.iter().map(|(i, _)| i.clone()).collect(),
            usage: procs.iter().map(|(i, u)| (i.pid, *u)).collect(),
            sessions: vec![("s1".into(), session_pids.to_vec())],
        }
    }

    fn sampler(c: &Clock) -> Sampler {
        Sampler::new(Duration::from_secs(10), c.wall)
    }

    #[test]
    fn the_first_reading_makes_no_point() {
        let c = Clock::new();
        let mut s = sampler(&c);
        let p = info(&c, 10, 1, -1000, "bash");
        assert!(s
            .ingest(
                c.at(0, 0),
                reading(totals(0, 0, 0), &[(p, usage(1.0, 1, 0))], &[10])
            )
            .is_none());
        assert!(s.history(MachinePeriod::Hour).is_empty());
    }

    #[test]
    fn cpu_is_a_share_of_the_whole_computer() {
        let c = Clock::new();
        let mut s = sampler(&c);
        let p = info(&c, 10, 1, -1000, "cargo");
        s.ingest(
            c.at(0, 0),
            reading(totals(0, 0, 0), &[(p.clone(), usage(5.0, 1, 0))], &[10]),
        );
        // 10 s later the process has used 10 more cpu seconds of 4 cores x 10 s = 25 %
        let point = s
            .ingest(
                c.at(10, 0),
                reading(totals(300, 400, 0), &[(p, usage(15.0, 1, 0))], &[10]),
            )
            .unwrap();
        assert_eq!(point.total.cpu_percent, Some(75.0));
        assert!((point.sessions["s1"].cpu_percent.unwrap() - 25.0).abs() < 1e-9);
    }

    #[test]
    fn disk_and_network_are_bytes_per_second_and_memory_is_summed() {
        let c = Clock::new();
        let mut s = sampler(&c);
        let a = info(&c, 10, 1, -1000, "a");
        let b = info(&c, 11, 10, -900, "b");
        s.ingest(
            c.at(0, 0),
            reading(
                totals(0, 0, 10 * GB),
                &[
                    (a.clone(), usage(0.0, 100, 1000)),
                    (b.clone(), usage(0.0, 50, 0)),
                ],
                &[10, 11],
            ),
        );
        let point = s
            .ingest(
                c.at(10, 0),
                reading(
                    totals(0, 100, 10 * GB + 500),
                    &[(a, usage(0.0, 100, 6000)), (b, usage(0.0, 50, 4000))],
                    &[10, 11],
                ),
            )
            .unwrap();
        assert_eq!(point.total.disk_bytes_per_second, Some(50.0));
        let load = point.sessions["s1"];
        assert_eq!(load.disk_bytes_per_second, Some(900.0));
        assert_eq!(load.memory_bytes, Some(150));
        assert_eq!(s.sessions()[0].process_count, 2);
    }

    #[test]
    fn a_reused_pid_is_a_new_process_and_never_a_spike_or_negative() {
        let c = Clock::new();
        let mut s = sampler(&c);
        let old = info(&c, 10, 1, -1000, "old");
        s.ingest(
            c.at(0, 0),
            reading(totals(0, 0, 0), &[(old, usage(900.0, 1, 5 * GB))], &[10]),
        );
        // same pid, different start time, older than the last sample, huge counters
        let reused = info(&c, 10, 1, -500, "other");
        let point = s
            .ingest(
                c.at(10, 0),
                reading(
                    totals(0, 100, 0),
                    &[(reused, usage(5000.0, 1, 90 * GB))],
                    &[10],
                ),
            )
            .unwrap();
        let load = point.sessions["s1"];
        assert_eq!(load.cpu_percent, Some(0.0));
        assert_eq!(load.disk_bytes_per_second, Some(0.0));
    }

    #[test]
    fn a_process_that_ended_does_not_make_the_session_negative() {
        let c = Clock::new();
        let mut s = sampler(&c);
        let a = info(&c, 10, 1, -1000, "a");
        let b = info(&c, 11, 10, -900, "b");
        s.ingest(
            c.at(0, 0),
            reading(
                totals(0, 0, 0),
                &[(a.clone(), usage(1.0, 10, 100)), (b, usage(50.0, 10, 100))],
                &[10, 11],
            ),
        );
        let point = s
            .ingest(
                c.at(10, 0),
                reading(totals(0, 100, 0), &[(a, usage(3.0, 10, 200))], &[10, 11]),
            )
            .unwrap();
        let load = point.sessions["s1"];
        assert!((load.cpu_percent.unwrap() - 5.0).abs() < 1e-9);
        assert_eq!(load.disk_bytes_per_second, Some(10.0));
        assert_eq!(s.sessions()[0].process_count, 1);
    }

    #[test]
    fn a_process_that_appeared_counts_only_if_it_started_since_the_last_sample() {
        let c = Clock::new();
        let mut s = sampler(&c);
        let a = info(&c, 10, 1, -1000, "a");
        s.ingest(
            c.at(0, 0),
            reading(totals(0, 0, 0), &[(a.clone(), usage(0.0, 1, 0))], &[10]),
        );
        let young = info(&c, 20, 10, 4, "rustc");
        let old = info(&c, 21, 10, -4000, "attached");
        let point = s
            .ingest(
                c.at(10, 0),
                reading(
                    totals(0, 100, 0),
                    &[
                        (a, usage(0.0, 1, 0)),
                        (young, usage(4.0, 1, 0)),
                        (old, usage(800.0, 1, 0)),
                    ],
                    &[10, 20, 21],
                ),
            )
            .unwrap();
        // 4 cpu seconds of 40 available core-seconds
        assert!((point.sessions["s1"].cpu_percent.unwrap() - 10.0).abs() < 1e-9);
    }

    #[test]
    fn a_long_gap_makes_no_point_and_the_next_sample_is_normal_again() {
        let c = Clock::new();
        let mut s = sampler(&c);
        let a = info(&c, 10, 1, -1000, "a");
        let r = |cpu: f64, busy, total| {
            reading(
                totals(busy, total, 0),
                &[(a.clone(), usage(cpu, 1, 0))],
                &[10],
            )
        };
        s.ingest(c.at(0, 0), r(0.0, 0, 0));
        assert!(s.ingest(c.at(10, 0), r(1.0, 10, 100)).is_some());
        // blocked for a minute: no point, no spike
        assert!(s.ingest(c.at(70, 0), r(60.0, 5000, 5100)).is_none());
        let next = s.ingest(c.at(80, 0), r(61.0, 5010, 5200)).unwrap();
        assert!((next.sessions["s1"].cpu_percent.unwrap() - 2.5).abs() < 1e-9);
        assert_eq!(s.history(MachinePeriod::Hour).len(), 2);
    }

    #[test]
    fn a_sleep_of_the_computer_makes_no_point() {
        let c = Clock::new();
        let mut s = sampler(&c);
        let a = info(&c, 10, 1, -1000, "a");
        let r = |cpu: f64| reading(totals(0, 100, 0), &[(a.clone(), usage(cpu, 1, 0))], &[10]);
        s.ingest(c.at(0, 0), r(0.0));
        // the monotonic clock advanced 10 s while the wall clock jumped 8 hours
        assert!(s.ingest(c.at(10, 8 * 3600), r(9.0)).is_none());
        assert!(s.ingest(c.at(20, 8 * 3600), r(10.0)).is_some());
    }

    #[test]
    fn a_counter_that_goes_down_is_not_available_instead_of_negative() {
        let c = Clock::new();
        let mut s = sampler(&c);
        let a = info(&c, 10, 1, -1000, "a");
        s.ingest(
            c.at(0, 0),
            reading(
                totals(0, 0, 10 * GB),
                &[(a.clone(), usage(0.0, 1, 0))],
                &[10],
            ),
        );
        let point = s
            .ingest(
                c.at(10, 0),
                reading(totals(0, 100, GB), &[(a, usage(0.0, 1, 0))], &[10]),
            )
            .unwrap();
        assert_eq!(point.total.disk_bytes_per_second, None);
        assert_eq!(point.total.network_bytes_per_second, None);
        assert_eq!(point.total.cpu_percent, Some(0.0));
    }

    #[test]
    fn a_figure_one_process_hides_is_none_for_the_session() {
        let c = Clock::new();
        let mut s = sampler(&c);
        let a = info(&c, 10, 1, -1000, "a");
        let b = info(&c, 11, 10, -900, "b");
        let hidden = ProcUsage {
            memory_bytes: None,
            disk_bytes: None,
            disk_written_bytes: None,
            ..usage(0.0, 0, 0)
        };
        let r = |n: u64| {
            reading(
                totals(n * 10, n * 100, 0),
                &[(a.clone(), usage(0.0, 7, 0)), (b.clone(), hidden)],
                &[10, 11],
            )
        };
        s.ingest(c.at(0, 0), r(0));
        let point = s.ingest(c.at(10, 0), r(1)).unwrap();
        let load = point.sessions["s1"];
        assert_eq!(load.memory_bytes, None);
        assert_eq!(load.disk_bytes_per_second, None);
        assert_eq!(load.cpu_percent, Some(0.0));
        assert_eq!(s.today().unwrap().agents_written_bytes, None);
    }

    #[test]
    fn network_rate_uses_the_counters_own_clock_and_holds_until_a_newer_reading() {
        let c = Clock::new();
        let mut s = sampler(&c);
        let a = info(&c, 10, 1, -1000, "a");
        let with_net = |bytes: u64, at: u64| ProcUsage {
            network: Some(NetCounter {
                bytes,
                at: c.mono + Duration::from_secs(at),
            }),
            ..usage(0.0, 1, 0)
        };
        let r = |u: ProcUsage| reading(totals(0, 100, 0), &[(a.clone(), u)], &[10]);
        s.ingest(c.at(0, 0), r(with_net(1000, 0)));
        // nettop answered 4 s after it was asked: its reading is stamped 14 s
        let p = s.ingest(c.at(10, 0), r(with_net(3800, 14))).unwrap();
        assert_eq!(
            p.sessions["s1"].network_bytes_per_second,
            Some(2800.0 / 14.0)
        );
        // nothing new arrived: the last rate stands, not zero
        let p = s.ingest(c.at(20, 0), r(with_net(3800, 14))).unwrap();
        assert_eq!(p.sessions["s1"].network_bytes_per_second, Some(200.0));
    }

    #[test]
    fn groups_are_by_name_heaviest_first_and_at_most_eight() {
        let c = Clock::new();
        let mut s = sampler(&c);
        let mut procs = Vec::new();
        for i in 0..12u32 {
            procs.push(info(&c, 10 + i, 1, -1000, &format!("tool{}", i % 10)));
        }
        let pids: Vec<u32> = procs.iter().map(|p| p.pid).collect();
        let at = |cpu_each: f64| -> Vec<(ProcInfo, ProcUsage)> {
            procs
                .iter()
                .map(|p| (p.clone(), usage(cpu_each * f64::from(p.pid), 1, 0)))
                .collect()
        };
        s.ingest(c.at(0, 0), reading(totals(0, 0, 0), &at(0.0), &pids));
        s.ingest(c.at(10, 0), reading(totals(0, 100, 0), &at(0.1), &pids));
        let groups = &s.sessions()[0].processes;
        assert_eq!(groups.len(), 8);
        assert_eq!(groups[0].name, "tool1");
        assert_eq!(groups[0].count, 2);
        assert!(groups
            .windows(2)
            .all(|w| w[0].cpu_percent >= w[1].cpu_percent));
        assert_eq!(s.sessions()[0].process_count, 12);
    }

    #[test]
    fn today_starts_at_midnight_or_core_start_whichever_is_later() {
        let c = Clock::new();
        let a = info(&c, 10, 1, -1000, "a");
        let run = |started: DateTime<Utc>| {
            let mut s = Sampler::new(Duration::from_secs(10), started);
            let r = |cpu: f64, w: u64| {
                let n = cpu as u64;
                reading(
                    totals(n * 10, n * 100, 0),
                    &[(a.clone(), usage(cpu, 1, w))],
                    &[10],
                )
            };
            s.ingest(c.at(0, 0), r(0.0, 0));
            s.ingest(c.at(10, 0), r(1.0, 1000));
            s.ingest(c.at(20, 0), r(2.0, 3000));
            s.today().unwrap()
        };
        let midnight = c.wall - chrono::Duration::hours(3);
        assert_eq!(run(c.wall - chrono::Duration::hours(10)).since, midnight);
        assert_eq!(run(c.wall).since, c.wall);
        let day = run(c.wall);
        assert_eq!(day.agents_written_bytes, Some(1500));
        assert_eq!(day.peak_memory_bytes, 8 * GB);
    }

    #[test]
    fn today_restarts_at_the_next_midnight() {
        let c = Clock::new();
        let a = info(&c, 10, 1, -1000, "a");
        let mut s = sampler(&c);
        let r = |n: u64| {
            reading(
                totals(n, n * 100, 0),
                &[(a.clone(), usage(0.0, 1, 0))],
                &[10],
            )
        };
        s.ingest(c.at(0, 0), r(0));
        s.ingest(c.at(10, 0), r(1));
        let before = s.today().unwrap().since;
        let mut tick = c.at(20, 0);
        tick.day_start = c.wall + chrono::Duration::seconds(15);
        s.ingest(tick, r(2));
        assert_ne!(s.today().unwrap().since, before);
        assert_eq!(s.today().unwrap().since, tick.day_start);
    }
}
