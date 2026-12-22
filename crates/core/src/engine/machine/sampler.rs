//! Turns readings of the counters into rates, shares and history. Knows nothing about the
//! platform: the caller hands it plain readings, so every case is testable with invented ones.
//!
//! Readings come every `interval / 5` (a "step"); every fifth carries the whole-computer
//! counters and ends a point. Between two points the steps are accumulated, so a process that
//! starts and ends inside one interval still counts if a step saw it.
//!
//! Rules that keep the figures honest:
//! - rates are differences per process (pid plus start time), so a process that ended or
//!   appeared never produces a negative or an enormous figure;
//! - a process first seen counts only what it has done since the last step if it started
//!   after that step; an older one is counted from the next step on;
//! - processor time of children that were started and collected between two steps is found in
//!   the `child_cpu_nanos` of their parent: the session's work is the change of the sum of
//!   (own + collected children) over its tree, never below what the live processes did
//!   themselves (an orphan nobody collected takes its counters with it);
//! - after a long gap (the laptop slept, Core was stopped) the baselines are reset and no
//!   point is made for the gap;
//! - a figure is `None` as soon as any process of the group hides it.

use super::history::History;
use super::probe::{NetCounter, ProcInfo, ProcUsage, Totals};
use chrono::{DateTime, Utc};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::{Duration, Instant};
use switchyard_proto::{
    Load, MachineDay, MachinePeriod, MachinePoint, MachineSession, ProcessGroup,
};

pub const MAX_GROUPS: usize = 8;
/// Readings per point.
pub const STEPS_PER_POINT: u32 = 5;

/// When the reading was taken: the monotonic clock for durations, the wall clock for labels and
/// for noticing a sleep, and the start of the owner's day.
#[derive(Debug, Clone, Copy)]
pub struct Tick {
    pub mono: Instant,
    pub wall: DateTime<Utc>,
    pub day_start: DateTime<Utc>,
}

pub struct Reading {
    /// Only on the readings that end a point (every `interval`).
    pub totals: Option<Totals>,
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

struct Step {
    mono: Instant,
    wall: DateTime<Utc>,
    procs: HashMap<Key, ProcState>,
    members: HashMap<String, HashSet<Key>>,
}

/// What a process was at the last step, as far as this session's tree is concerned.
#[derive(Clone, Copy)]
enum Base<'a> {
    /// Part of the tree before: the difference to this state counts.
    Known(&'a ProcState),
    /// Started after the last step: everything it did counts.
    Young,
    /// Older than the last step but new to the tree: counted from the next step on.
    Joined,
}

#[derive(Default)]
struct GroupAcc {
    cpu_nanos: f64,
    count: u32,
    memory: u64,
}

struct SessionAcc {
    cpu_nanos: f64,
    cpu_known: bool,
    disk_bytes: f64,
    disk_known: bool,
    net_bytes: f64,
    net_known: bool,
    written: u64,
    written_known: bool,
    memory_sum: f64,
    memory_steps: u32,
    memory_known: bool,
    groups: BTreeMap<String, GroupAcc>,
    live_count: u32,
    last_step: u64,
}

impl Default for SessionAcc {
    fn default() -> Self {
        Self {
            cpu_nanos: 0.0,
            cpu_known: true,
            disk_bytes: 0.0,
            disk_known: true,
            net_bytes: 0.0,
            net_known: true,
            written: 0,
            written_known: true,
            memory_sum: 0.0,
            memory_steps: 0,
            memory_known: true,
            groups: BTreeMap::new(),
            live_count: 0,
            last_step: 0,
        }
    }
}

#[derive(Clone, Copy, Default)]
struct ProcRate {
    cpu_nanos: Option<u64>,
    disk: Option<u64>,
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
    prev: Option<Step>,
    /// The whole-computer counters of the last point and when they were read.
    totals_prev: Option<(Instant, Totals)>,
    cores: u32,
    window: BTreeMap<String, SessionAcc>,
    step_no: u64,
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
            totals_prev: None,
            cores: super::system_cores(),
            window: BTreeMap::new(),
            step_no: 0,
            history: History::default(),
            today: None,
            sessions: Vec::new(),
        }
    }

    pub fn interval_seconds(&self) -> u32 {
        self.interval.as_secs().max(1) as u32
    }

    /// How often `ingest` wants a reading.
    pub fn step(&self) -> Duration {
        self.interval / STEPS_PER_POINT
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
    fn is_gap(&self, prev: &Step, tick: &Tick) -> bool {
        let Some(mono) = tick.mono.checked_duration_since(prev.mono) else {
            return true;
        };
        if mono < self.step() / 4 || mono > self.interval * 3 {
            return true;
        }
        // The monotonic clock stands still while the computer sleeps, the wall clock does not.
        let wall = (tick.wall - prev.wall).num_milliseconds() as f64 / 1000.0;
        wall < 0.0 || (wall - mono.as_secs_f64()).abs() > self.interval.as_secs_f64()
    }

    /// Takes a reading. Returns the new point when the reading carries the whole-computer
    /// counters and the window since the last one is usable; `None` otherwise (also for the
    /// first reading and after a gap).
    pub fn ingest(&mut self, tick: Tick, reading: Reading) -> Option<MachinePoint> {
        self.step_no += 1;
        let names: HashMap<u32, &ProcInfo> = reading.table.iter().map(|p| (p.pid, p)).collect();
        let mut procs: HashMap<Key, ProcState> = HashMap::new();
        let mut members: HashMap<String, HashSet<Key>> = HashMap::new();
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
        for (id, pids) in &reading.sessions {
            let keys = pids
                .iter()
                .filter_map(|p| Some((*p, names.get(p)?.start_unix_micros)))
                .filter(|k| procs.contains_key(k))
                .collect();
            members.insert(id.clone(), keys);
        }
        if let Some(t) = &reading.totals {
            self.cores = t.cores.max(1);
        }
        let prev = self.prev.take();
        let usable = prev.filter(|p| !self.is_gap(p, &tick));
        let Some(prev) = usable else {
            self.sessions = Vec::new();
            self.window.clear();
            self.totals_prev = reading.totals.map(|t| (tick.mono, t));
            self.prev = Some(Step {
                mono: tick.mono,
                wall: tick.wall,
                procs,
                members,
            });
            return None;
        };
        let seconds = tick.mono.duration_since(prev.mono).as_secs_f64().max(0.001);
        self.accumulate(
            &prev, &tick, seconds, &reading, &names, &mut procs, &members,
        );
        self.prev = Some(Step {
            mono: tick.mono,
            wall: tick.wall,
            procs,
            members,
        });
        let totals = reading.totals?;
        let Some((since, before)) = self.totals_prev.replace((tick.mono, totals)) else {
            // no whole-computer baseline yet: this reading starts the window
            self.window.clear();
            return None;
        };
        let window = tick.mono.duration_since(since).as_secs_f64().max(0.001);
        let point = self.close_window(&tick, window, &before, &totals);
        self.window.clear();
        Some(point)
    }

    #[allow(clippy::too_many_arguments)]
    fn accumulate(
        &mut self,
        prev: &Step,
        tick: &Tick,
        seconds: f64,
        reading: &Reading,
        names: &HashMap<u32, &ProcInfo>,
        procs: &mut HashMap<Key, ProcState>,
        members: &HashMap<String, HashSet<Key>>,
    ) {
        let cores = f64::from(self.cores.max(1));
        let machine_nanos = seconds * cores * 1e9;
        let wall_before = prev.wall.timestamp_micros();
        for (id, _) in &reading.sessions {
            let now_keys = &members[id];
            if now_keys.is_empty() {
                continue;
            }
            let was_member = prev.members.get(id);
            let acc = self.window.entry(id.clone()).or_default();
            let mut s_now: i128 = 0;
            let mut s_before: i128 = 0;
            let mut floor: i128 = 0;
            let mut memory: Option<u64> = Some(0);
            let mut step_groups: BTreeMap<&str, GroupAcc> = BTreeMap::new();
            for key in now_keys {
                let (pid, start) = *key;
                let (Some(info), Some(state)) = (names.get(&pid), procs.get(key).copied()) else {
                    continue;
                };
                let u = state.usage;
                let known = prev
                    .procs
                    .get(key)
                    .filter(|_| was_member.is_some_and(|m| m.contains(key)));
                let base = match known {
                    Some(b) => Base::Known(b),
                    None if start as i64 >= wall_before - 1_000_000 => Base::Young,
                    None => Base::Joined,
                };
                // processor time
                let total_of =
                    |u: &ProcUsage| u.cpu_nanos.map(|o| o + u.child_cpu_nanos.unwrap_or(0));
                let rates = match (u.cpu_nanos, total_of(&u)) {
                    (Some(own), Some(total)) => {
                        s_now += i128::from(total);
                        match base {
                            Base::Known(b) => match (b.usage.cpu_nanos, total_of(&b.usage)) {
                                (Some(bo), Some(bt)) => {
                                    s_before += i128::from(bt);
                                    floor += i128::from(own.saturating_sub(bo));
                                    Some(own.saturating_sub(bo))
                                }
                                _ => {
                                    acc.cpu_known = false;
                                    None
                                }
                            },
                            Base::Young => {
                                floor += i128::from(own);
                                Some(own)
                            }
                            Base::Joined => {
                                s_before += i128::from(total);
                                Some(0)
                            }
                        }
                    }
                    _ => {
                        acc.cpu_known = false;
                        None
                    }
                };
                let delta = |now: Option<u64>, was: Option<u64>| -> Option<u64> {
                    let now = now?;
                    match base {
                        Base::Known(_) => was.map(|w| now.saturating_sub(w)),
                        Base::Young => Some(now),
                        Base::Joined => Some(0),
                    }
                };
                let rate_row = ProcRate {
                    cpu_nanos: rates,
                    disk: delta(
                        u.disk_bytes,
                        if let Base::Known(b) = base {
                            b.usage.disk_bytes
                        } else {
                            None
                        },
                    ),
                    written: delta(
                        u.disk_written_bytes,
                        if let Base::Known(b) = base {
                            b.usage.disk_written_bytes
                        } else {
                            None
                        },
                    ),
                };
                match rate_row.disk {
                    Some(d) => acc.disk_bytes += d as f64,
                    None => acc.disk_known = false,
                }
                match rate_row.written {
                    Some(w) => acc.written += w,
                    None => acc.written_known = false,
                }
                let net = net_step(u.network, base, seconds);
                if let Some(st) = procs.get_mut(key) {
                    st.net_rate = net.map(|(rate, _)| rate);
                }
                match net {
                    Some((_, bytes)) => acc.net_bytes += bytes,
                    None => acc.net_known = false,
                }
                memory = memory.zip(u.memory_bytes).map(|(a, b)| a + b);
                let g = step_groups.entry(info.name.as_str()).or_default();
                g.count += 1;
                g.cpu_nanos += rate_row.cpu_nanos.unwrap_or(0) as f64;
                g.memory += u.memory_bytes.unwrap_or(0);
            }
            // members that left the tree take their counters with them
            if let Some(before) = was_member {
                for key in before.difference(now_keys) {
                    match prev.procs.get(key).map(|p| (p.usage.cpu_nanos, p.usage)) {
                        Some((Some(own), u)) => {
                            s_before += i128::from(own + u.child_cpu_nanos.unwrap_or(0));
                        }
                        _ => acc.cpu_known = false,
                    }
                }
            }
            acc.cpu_nanos += ((s_now - s_before).max(floor).max(0) as f64).min(machine_nanos);
            match memory {
                Some(m) => {
                    acc.memory_sum += m as f64;
                    acc.memory_steps += 1;
                }
                None => acc.memory_known = false,
            }
            for (name, g) in step_groups {
                let slot = acc.groups.entry(name.to_string()).or_default();
                slot.cpu_nanos += g.cpu_nanos;
                slot.count = g.count;
                slot.memory = g.memory;
            }
            acc.live_count = now_keys.len() as u32;
            acc.last_step = self.step_no;
        }
        let _ = tick;
    }

    fn close_window(
        &mut self,
        tick: &Tick,
        seconds: f64,
        before: &Totals,
        now: &Totals,
    ) -> MachinePoint {
        let cores = f64::from(self.cores.max(1));
        let total = Load {
            cpu_percent: cpu_share(before, now),
            // 0 means the system did not say
            memory_bytes: Some(now.memory_used).filter(|m| *m > 0),
            disk_bytes_per_second: counter_rate(before.disk_bytes, now.disk_bytes, seconds),
            network_bytes_per_second: counter_rate(
                before.network_bytes,
                now.network_bytes,
                seconds,
            ),
        };
        let mut session_loads = BTreeMap::new();
        let mut summaries = Vec::new();
        let mut written_sum = 0u64;
        let mut written_known = true;
        let share = |nanos: f64| (nanos / 1e9 / seconds / cores * 100.0).clamp(0.0, 100.0);
        for (id, acc) in &self.window {
            session_loads.insert(
                id.clone(),
                Load {
                    cpu_percent: acc.cpu_known.then(|| share(acc.cpu_nanos)),
                    memory_bytes: (acc.memory_known && acc.memory_steps > 0)
                        .then(|| (acc.memory_sum / f64::from(acc.memory_steps)).round() as u64),
                    disk_bytes_per_second: acc.disk_known.then(|| acc.disk_bytes / seconds),
                    network_bytes_per_second: acc.net_known.then(|| acc.net_bytes / seconds),
                },
            );
            written_sum += acc.written;
            written_known &= acc.written_known;
            if acc.last_step != self.step_no {
                continue; // ended inside this window: its past points stay, it is not listed
            }
            let mut groups: Vec<ProcessGroup> = acc
                .groups
                .iter()
                .map(|(name, g)| ProcessGroup {
                    name: name.clone(),
                    count: g.count,
                    cpu_percent: share(g.cpu_nanos),
                    memory_bytes: g.memory,
                })
                .collect();
            groups.sort_by(|a, b| {
                b.cpu_percent
                    .total_cmp(&a.cpu_percent)
                    .then(b.memory_bytes.cmp(&a.memory_bytes))
                    .then(a.name.cmp(&b.name))
            });
            groups.truncate(MAX_GROUPS);
            summaries.push(MachineSession {
                session_id: id.clone(),
                processes: groups,
                process_count: acc.live_count,
                folder_bytes: None,
            });
        }
        let point = MachinePoint {
            at: tick.wall,
            total,
            sessions: session_loads,
        };
        self.update_today(tick, &point, written_sum, written_known);
        self.history.push(point.clone());
        self.sessions = summaries;
        point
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
/// previous rate stands. Returns the rate and the bytes this step adds.
fn net_step(now: Option<NetCounter>, base: Base, seconds: f64) -> Option<(f64, f64)> {
    let now = now?;
    match base {
        Base::Known(b) => {
            let rate = match b.usage.network {
                Some(was) if now.at > was.at => rate(
                    now.bytes.saturating_sub(was.bytes),
                    now.at.duration_since(was.at).as_secs_f64(),
                ),
                Some(_) => b.net_rate?,
                None => return None,
            };
            Some((rate, rate * seconds))
        }
        // All the traffic of a young process is new. It is counted here once, so the rate held
        // until nettop answers again is 0, not these bytes over again.
        Base::Young => Some((0.0, now.bytes as f64)),
        Base::Joined => Some((0.0, 0.0)),
    }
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
            child_cpu_nanos: None,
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
            totals: Some(t),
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

    // ---- work of children that live shorter than the interval ----

    fn with_child(mut u: ProcUsage, child_secs: f64) -> ProcUsage {
        u.child_cpu_nanos = Some((child_secs * 1e9) as u64);
        u
    }

    /// A reading between two points: processes only, no whole-computer counters.
    fn step(procs: &[(ProcInfo, ProcUsage)], session_pids: &[u32]) -> Reading {
        Reading {
            totals: None,
            ..reading(totals(0, 0, 0), procs, session_pids)
        }
    }

    /// Feeds readings at 0 s (a point boundary) and at 10 s, returns the point of the window.
    fn two_boundaries(
        c: &Clock,
        first: Vec<(ProcInfo, ProcUsage)>,
        pids_first: &[u32],
        last: Vec<(ProcInfo, ProcUsage)>,
        pids_last: &[u32],
    ) -> (Sampler, MachinePoint) {
        let mut s = sampler(c);
        s.ingest(c.at(0, 0), reading(totals(0, 0, 0), &first, pids_first));
        let point = s
            .ingest(c.at(10, 0), reading(totals(0, 100, 0), &last, pids_last))
            .unwrap();
        (s, point)
    }

    fn cpu_of(point: &MachinePoint) -> f64 {
        point.sessions["s1"].cpu_percent.unwrap()
    }

    #[test]
    fn a_child_collected_between_two_samples_is_counted_once() {
        let c = Clock::new();
        let p = info(&c, 10, 1, -1000, "cargo");
        let (_, point) = two_boundaries(
            &c,
            vec![(p.clone(), with_child(usage(1.0, 1, 0), 0.0))],
            &[10],
            vec![(p, with_child(usage(1.5, 1, 0), 4.0))],
            &[10],
        );
        // 0.5 s of its own and 4 s of rustc on 4 cores over 10 s
        assert!((cpu_of(&point) - 11.25).abs() < 1e-9, "{}", cpu_of(&point));
    }

    #[test]
    fn a_child_seen_alive_and_collected_since_is_not_counted_twice() {
        let c = Clock::new();
        let p = info(&c, 10, 1, -1000, "cargo");
        let child = info(&c, 11, 10, -500, "rustc");
        let (_, point) = two_boundaries(
            &c,
            vec![
                (p.clone(), with_child(usage(1.0, 1, 0), 0.0)),
                (child, usage(3.0, 1, 0)),
            ],
            &[10, 11],
            // the child ended with 7 s in all, the parent collected it
            vec![(p, with_child(usage(1.2, 1, 0), 7.0))],
            &[10],
        );
        // 0.2 s of the parent and the 4 s the child did after it was seen
        assert!((cpu_of(&point) - 10.5).abs() < 1e-9, "{}", cpu_of(&point));
    }

    #[test]
    fn an_orphan_nobody_collected_never_makes_the_figure_negative() {
        let c = Clock::new();
        let p = info(&c, 10, 1, -1000, "sh");
        let child = info(&c, 11, 10, -500, "burst");
        let (_, point) = two_boundaries(
            &c,
            vec![(p.clone(), usage(1.0, 1, 0)), (child, usage(30.0, 1, 0))],
            &[10, 11],
            vec![(p, usage(1.2, 1, 0))],
            &[10],
        );
        // only what the parent did: the orphan left with its counters
        assert!((cpu_of(&point) - 0.5).abs() < 1e-9, "{}", cpu_of(&point));
    }

    #[test]
    fn grandchildren_collected_through_their_parent_count_once() {
        let c = Clock::new();
        let p = info(&c, 10, 1, -1000, "sh");
        let child = info(&c, 11, 10, -900, "make");
        let grand = info(&c, 12, 11, -800, "cc");
        let (_, point) = two_boundaries(
            &c,
            vec![
                (p.clone(), usage(1.0, 1, 0)),
                (child.clone(), with_child(usage(2.0, 1, 0), 0.0)),
                (grand, usage(3.0, 1, 0)),
            ],
            &[10, 11, 12],
            // cc ended with 6 s in all and make collected it
            vec![
                (p, usage(1.0, 1, 0)),
                (child, with_child(usage(2.5, 1, 0), 6.0)),
            ],
            &[10, 11],
        );
        // 0.5 s of make and the 3 s cc did after it was seen
        assert!((cpu_of(&point) - 8.75).abs() < 1e-9, "{}", cpu_of(&point));
    }

    #[test]
    fn work_of_children_is_clamped_to_the_machine() {
        let c = Clock::new();
        let p = info(&c, 10, 1, -1000, "sh");
        let (_, point) = two_boundaries(
            &c,
            vec![(p.clone(), with_child(usage(1.0, 1, 0), 0.0))],
            &[10],
            vec![(p, with_child(usage(1.0, 1, 0), 1000.0))],
            &[10],
        );
        assert_eq!(cpu_of(&point), 100.0);
    }

    // ---- sub-samples between two points ----

    #[test]
    fn bursts_seen_between_two_points_add_up_even_if_they_end_before_the_next() {
        let c = Clock::new();
        let mut s = sampler(&c);
        let p = info(&c, 10, 1, -1000, "sh");
        let burst = info(&c, 11, 10, 1, "perl");
        let base = |extra: Vec<(ProcInfo, ProcUsage)>, pids: &[u32]| {
            let mut v = vec![(p.clone(), usage(1.0, 100, 0))];
            v.extend(extra);
            (v, pids.to_vec())
        };
        let (v, ids) = base(vec![], &[10]);
        s.ingest(c.at(0, 0), reading(totals(0, 0, 0), &v, &ids));
        // the burst started at 1 s, is seen at 2 s and 4 s, is gone (orphaned) at 6 s
        let (v, ids) = base(vec![(burst.clone(), usage(1.5, 300, 0))], &[10, 11]);
        assert!(s.ingest(c.at(2, 0), step(&v, &ids)).is_none());
        let (v, ids) = base(vec![(burst, usage(3.5, 500, 0))], &[10, 11]);
        assert!(s.ingest(c.at(4, 0), step(&v, &ids)).is_none());
        let (v, ids) = base(vec![], &[10]);
        assert!(s.ingest(c.at(6, 0), step(&v, &ids)).is_none());
        let point = s
            .ingest(c.at(10, 0), reading(totals(0, 100, 0), &v, &ids))
            .unwrap();
        // 3.5 s of the burst on 4 cores over 10 s; the mean memory of five readings
        assert!((cpu_of(&point) - 8.75).abs() < 1e-9, "{}", cpu_of(&point));
        let load = point.sessions["s1"];
        // the readings of the window: 400, 600, 100, 100
        assert_eq!(load.memory_bytes, Some(300));
        // the finished burst is still in the list of its point
        let groups = &s.sessions()[0].processes;
        let perl = groups.iter().find(|g| g.name == "perl").expect("perl");
        assert!((perl.cpu_percent - 8.75).abs() < 1e-9);
        assert_eq!(perl.memory_bytes, 500);
        assert_eq!(perl.count, 1);
        assert_eq!(groups[0].name, "perl");
        // only the shell is alive now
        assert_eq!(s.sessions()[0].process_count, 1);
    }

    #[test]
    fn disk_and_network_of_a_burst_seen_in_a_sub_sample_are_in_the_point() {
        let c = Clock::new();
        let mut s = sampler(&c);
        let p = info(&c, 10, 1, -1000, "sh");
        let dd = info(&c, 11, 10, 1, "dd");
        let mut at = |secs: u64, extra: Vec<(ProcInfo, ProcUsage)>, whole: bool| {
            let quiet = ProcUsage {
                network: Some(NetCounter {
                    bytes: 0,
                    at: c.mono + Duration::from_secs(secs),
                }),
                ..usage(1.0, 1, 0)
            };
            let mut v = vec![(p.clone(), quiet)];
            v.extend(extra);
            let pids: Vec<u32> = v.iter().map(|(i, _)| i.pid).collect();
            let r = if whole {
                reading(totals(0, secs * 10, 0), &v, &pids)
            } else {
                step(&v, &pids)
            };
            s.ingest(c.at(secs, 0), r)
        };
        at(0, vec![], true);
        let net = |bytes, secs| ProcUsage {
            network: Some(NetCounter {
                bytes,
                at: c.mono + Duration::from_secs(secs),
            }),
            ..usage(0.0, 1, 4000)
        };
        at(2, vec![(dd.clone(), net(2000, 2))], false);
        at(4, vec![(dd, net(5000, 4))], false);
        let point = at(10, vec![], true).unwrap();
        let load = point.sessions["s1"];
        // 4000 bytes seen written by dd, over 10 s
        assert_eq!(load.disk_bytes_per_second, Some(400.0));
        // 2000 bytes when first seen, 3000 more over the next two seconds
        assert_eq!(load.network_bytes_per_second, Some(500.0));
    }

    #[test]
    fn network_bytes_of_a_young_process_are_counted_once_until_nettop_answers_again() {
        let c = Clock::new();
        let mut s = sampler(&c);
        let p = info(&c, 10, 1, -1000, "sh");
        let dd = info(&c, 11, 10, 1, "dd");
        let mut at = |secs: u64, with_dd: bool, whole: bool| {
            let quiet = ProcUsage {
                network: Some(NetCounter {
                    bytes: 0,
                    at: c.mono + Duration::from_secs(secs),
                }),
                ..usage(1.0, 1, 0)
            };
            let mut v = vec![(p.clone(), quiet)];
            if with_dd {
                // nettop has answered once, at 2 s, and not since
                v.push((
                    dd.clone(),
                    ProcUsage {
                        network: Some(NetCounter {
                            bytes: 2000,
                            at: c.mono + Duration::from_secs(2),
                        }),
                        ..usage(0.0, 1, 0)
                    },
                ));
            }
            let pids: Vec<u32> = v.iter().map(|(i, _)| i.pid).collect();
            let r = if whole {
                reading(totals(0, secs * 10, 0), &v, &pids)
            } else {
                step(&v, &pids)
            };
            s.ingest(c.at(secs, 0), r)
        };
        at(0, false, true);
        at(2, true, false);
        at(4, true, false);
        at(6, true, false);
        at(8, true, false);
        let point = at(10, true, true).unwrap();
        // the 2000 bytes were read once; no newer reading means nothing more is known
        assert_eq!(
            point.sessions["s1"].network_bytes_per_second,
            Some(200.0)
        );
    }

    #[test]
    fn a_sleep_between_sub_samples_resets_the_window() {
        let c = Clock::new();
        let mut s = sampler(&c);
        let p = info(&c, 10, 1, -1000, "sh");
        let r = |cpu: f64, whole: bool| {
            let v = vec![(p.clone(), usage(cpu, 1, 0))];
            if whole {
                reading(totals(0, 100, 0), &v, &[10])
            } else {
                step(&v, &[10])
            }
        };
        s.ingest(c.at(0, 0), r(0.0, true));
        s.ingest(c.at(2, 0), r(1.0, false));
        // the computer slept for hours: nothing before it may leak into the next point
        assert!(s.ingest(c.at(4, 8 * 3600), r(1.0, false)).is_none());
        assert!(s.ingest(c.at(10, 8 * 3600), r(2.0, true)).is_none());
        let point = s.ingest(c.at(20, 8 * 3600), r(3.0, true)).unwrap();
        assert!((cpu_of(&point) - 2.5).abs() < 1e-9, "{}", cpu_of(&point));
    }
}
