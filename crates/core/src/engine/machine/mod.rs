//! `machine.status` (docs/api.md, "Machine"): the load of this computer and of the agents on it.
//!
//! A blocking sample every `machine_interval` reads the platform (`probe`), the sampler turns
//! the counters into rates (`sampler`), and the history keeps them in memory (`history`).

mod folder;
mod history;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
mod nettop;
mod probe;
mod procfs;
mod sampler;

use super::*;
use probe::{descendants, Probe};
use sampler::{Reading, Sampler, Tick};
use std::collections::HashMap;
use std::time::{Duration, Instant};
use switchyard_intake::usage::{DayZone, LocalZone};
use switchyard_proto::{MachinePeriod, MachineStatus};

/// One process of this user; `None` when it does not exist (any more) or is another user's.
#[cfg(target_os = "macos")]
pub(crate) fn process(pid: u32) -> Option<probe::ProcInfo> {
    macos::process_info(pid as i32)
}

#[cfg(target_os = "linux")]
pub(crate) fn process(pid: u32) -> Option<probe::ProcInfo> {
    linux::process_info(pid)
}

const DEFAULT_INTERVAL: Duration = Duration::from_secs(10);
const FOLDER_EVERY: Duration = Duration::from_secs(600);
const FOLDER_LIMIT: Duration = Duration::from_secs(10);

struct Folder {
    bytes: Option<u64>,
    measured_at: Instant,
    running: bool,
}

struct Inner {
    sampler: Sampler,
    folders: HashMap<String, Folder>,
    /// `(session id, pane pid)` as of the last whole-computer reading; tmux is asked only then.
    panes: Vec<(String, u32)>,
}

/// Everything `machine.status` keeps between samples.
pub(crate) struct MachineState {
    inner: Mutex<Inner>,
}

impl MachineState {
    pub(crate) fn new(interval: Option<Duration>) -> Self {
        Self {
            inner: Mutex::new(Inner {
                sampler: Sampler::new(interval.unwrap_or(DEFAULT_INTERVAL), Utc::now()),
                folders: HashMap::new(),
                panes: Vec::new(),
            }),
        }
    }
}

pub(super) async fn machine_loop(engine: Arc<Engine>) {
    let Some(interval) = engine.cfg.machine_interval else {
        return;
    };
    let probe = Arc::new(Mutex::new(probe::system_probe()));
    // the processes are read every step, the whole computer and tmux every point
    let mut ticker =
        tokio::time::interval((interval / sampler::STEPS_PER_POINT).max(Duration::from_millis(1)));
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut n = 0u32;
    loop {
        ticker.tick().await;
        let whole = n.is_multiple_of(sampler::STEPS_PER_POINT);
        n = n.wrapping_add(1);
        let (e, p) = (engine.clone(), probe.clone());
        let _ = tokio::task::spawn_blocking(move || {
            let mut probe = p.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            e.sample_machine(&mut **probe, whole);
        })
        .await;
    }
}

/// The start of the owner's day, local time. A day whose midnight the clocks skip begins at the
/// first moment that exists (`DayZone::midnight`), so it does not restart at every point.
fn local_midnight(now: DateTime<Utc>) -> DateTime<Utc> {
    day_start_in(&LocalZone, now)
}

fn day_start_in(zone: &dyn DayZone, now: DateTime<Utc>) -> DateTime<Utc> {
    zone.midnight(zone.day_of(now))
}

/// Reads the platform once: whole-computer counters, the process table and the counters of
/// every process in the trees below the given pane pids.
fn collect_reading(
    probe: &mut dyn Probe,
    panes: &[(String, u32)],
    whole: bool,
) -> (Reading, Instant) {
    let totals = whole.then(|| probe.totals());
    let taken = Instant::now();
    let roots: Vec<u32> = panes.iter().map(|(_, pid)| *pid).collect();
    // nothing to ask about: do not read the process table
    let table = if roots.is_empty() {
        Vec::new()
    } else {
        probe.tree(&roots)
    };
    let sessions: Vec<(String, Vec<u32>)> = panes
        .iter()
        .map(|(id, root)| (id.clone(), descendants(&table, &[*root])))
        .filter(|(_, pids)| !pids.is_empty())
        .collect();
    let mut wanted: Vec<u32> = sessions
        .iter()
        .flat_map(|(_, p)| p.iter().copied())
        .collect();
    wanted.sort_unstable();
    wanted.dedup();
    // also asked with nothing, so a probe can stop what it runs for the answer (nettop)
    let usage = probe.usage(&wanted);
    (
        Reading {
            totals,
            table,
            usage,
            sessions,
        },
        taken,
    )
}

fn system_cores() -> u32 {
    // SAFETY: sysconf has no preconditions.
    let n = unsafe { libc::sysconf(libc::_SC_NPROCESSORS_ONLN) };
    n.max(1) as u32
}

fn system_memory() -> u64 {
    // SAFETY: sysconf has no preconditions.
    let (pages, size) = unsafe {
        (
            libc::sysconf(libc::_SC_PHYS_PAGES),
            libc::sysconf(libc::_SC_PAGESIZE),
        )
    };
    (pages.max(0) as u64) * (size.max(0) as u64)
}

// the field widths of statvfs differ between systems
#[allow(clippy::unnecessary_cast)]
fn disk_free(path: &std::path::Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    // SAFETY: `c` is a valid C string and `st` is a properly sized, writable struct.
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c.as_ptr(), &mut st) } != 0 {
        return None;
    }
    Some(st.f_bavail as u64 * st.f_frsize as u64)
}

fn build_status(inner: &Inner, period: MachinePeriod, disk_free: Option<u64>) -> MachineStatus {
    let sessions = inner
        .sampler
        .sessions()
        .iter()
        .cloned()
        .map(|mut s| {
            s.folder_bytes = inner.folders.get(&s.session_id).and_then(|f| f.bytes);
            s
        })
        .collect();
    MachineStatus {
        cores: system_cores(),
        memory_total_bytes: system_memory(),
        disk_free_bytes: disk_free,
        interval_seconds: inner.sampler.interval_seconds(),
        history: inner.sampler.history(period),
        sessions,
        today: inner.sampler.today(),
    }
}

impl Engine {
    /// One sample. Blocking: call it off the async threads.
    fn sample_machine(&self, probe: &mut dyn Probe, whole: bool) {
        if whole {
            let panes = self.live_local_panes();
            self.machine.inner.lock().unwrap().panes = panes;
        }
        let panes = self.machine.inner.lock().unwrap().panes.clone();
        if panes.is_empty() && !whole {
            return;
        }
        let (reading, _taken) = collect_reading(probe, &panes, whole);
        let wall = Utc::now();
        let tick = Tick {
            mono: Instant::now(),
            wall,
            day_start: local_midnight(wall),
        };
        let live: Vec<String> = reading.sessions.iter().map(|(id, _)| id.clone()).collect();
        self.machine
            .inner
            .lock()
            .unwrap()
            .sampler
            .ingest(tick, reading);
        if whole {
            for id in live {
                self.measure_folder_if_due(&id);
            }
        }
    }

    /// `(session id, pane pid)` of the local sessions whose tmux session exists (or whose run is live).
    fn live_local_panes(&self) -> Vec<(String, u32)> {
        if self.direct() {
            return self.live_local_runs();
        }
        let Some(binary) = self.cfg.tmux_binary.clone() else {
            return Vec::new();
        };
        let Ok(tmux) = self.local_tmux(&binary) else {
            return Vec::new();
        };
        let Ok(panes) = tmux.pane_pids() else {
            return Vec::new();
        };
        let by_name: HashMap<&str, u32> = panes.iter().map(|(n, p)| (n.as_str(), *p)).collect();
        let Ok(sessions) = self.store.list_sessions() else {
            return Vec::new();
        };
        sessions
            .into_iter()
            .filter(|s| s.host == switchyard_proto::LOCAL_HOST)
            .filter_map(|s| Some((s.id, *by_name.get(s.tmux_target.as_str())?)))
            .collect()
    }

    /// The folder walk runs on its own blocking task, at most every ten minutes per session.
    fn measure_folder_if_due(&self, id: &str) {
        let Ok(Some(session)) = self.store.get_session(id) else {
            return;
        };
        let Some(me) = self.me.upgrade() else { return };
        let id = id.to_string();
        {
            let mut inner = self.machine.inner.lock().unwrap();
            let entry = inner.folders.entry(id.to_string()).or_insert(Folder {
                bytes: None,
                measured_at: Instant::now() - FOLDER_EVERY - Duration::from_secs(1),
                running: false,
            });
            if entry.running || entry.measured_at.elapsed() < FOLDER_EVERY {
                return;
            }
            entry.running = true;
        }
        std::thread::spawn(move || {
            let bytes = folder::folder_bytes(std::path::Path::new(&session.path), FOLDER_LIMIT);
            if let Some(f) = me.machine.inner.lock().unwrap().folders.get_mut(&id) {
                *f = Folder {
                    bytes,
                    measured_at: Instant::now(),
                    running: false,
                };
            }
        });
    }

    pub(crate) async fn machine_status(&self, period: MachinePeriod) -> ApiResult {
        let home = self.cfg.home.clone();
        let disk_free = tokio::task::spawn_blocking(move || disk_free(&home))
            .await
            .ok()
            .flatten();
        let inner = self.machine.inner.lock().unwrap();
        to_value(&build_status(&inner, period, disk_free))
    }
}

#[cfg(test)]
mod tests {
    use super::probe::{NetCounter, ProcInfo, ProcUsage, Totals};
    use super::*;

    /// Counts a fixed set of processes and remembers which pids it was asked about.
    struct Fake {
        asked: Vec<u32>,
        step: u64,
    }

    impl Probe for Fake {
        fn totals(&mut self) -> Totals {
            self.step += 1;
            Totals {
                cores: 2,
                cpu_busy_ticks: self.step * 10,
                cpu_total_ticks: self.step * 100,
                memory_used: 1 << 30,
                memory_total: 2 << 30,
                disk_bytes: Some(self.step * 1000),
                network_bytes: Some(self.step * 2000),
            }
        }
        fn processes(&mut self) -> Vec<ProcInfo> {
            let p = |pid, ppid, name: &str| ProcInfo {
                pid,
                ppid,
                start_unix_micros: 1_000_000 * u64::from(pid),
                name: name.into(),
            };
            vec![
                p(1, 0, "init"),
                p(100, 1, "bash"),
                p(101, 100, "claude"),
                p(300, 1, "unrelated"),
            ]
        }
        fn usage(&mut self, pids: &[u32]) -> HashMap<u32, ProcUsage> {
            self.asked = pids.to_vec();
            pids.iter()
                .map(|p| {
                    (
                        *p,
                        ProcUsage {
                            cpu_nanos: Some(self.step * 1_000_000_000),
                            child_cpu_nanos: None,
                            memory_bytes: Some(1000),
                            disk_bytes: Some(self.step * 100),
                            disk_written_bytes: Some(self.step * 50),
                            network: Some(NetCounter {
                                bytes: self.step * 10,
                                at: Instant::now(),
                            }),
                        },
                    )
                })
                .collect()
        }
    }

    #[test]
    fn only_the_trees_of_live_sessions_are_read() {
        let mut fake = Fake {
            asked: vec![],
            step: 0,
        };
        let (reading, _) =
            collect_reading(&mut fake, &[("s1".into(), 100), ("gone".into(), 999)], true);
        assert_eq!(fake.asked, vec![100, 101]);
        assert_eq!(reading.sessions, vec![("s1".to_string(), vec![100, 101])]);
    }

    /// Counts how often each part of the platform is read.
    struct Counting {
        inner: Fake,
        calls: Vec<&'static str>,
    }

    impl Probe for Counting {
        fn totals(&mut self) -> Totals {
            self.calls.push("totals");
            self.inner.totals()
        }
        fn processes(&mut self) -> Vec<ProcInfo> {
            self.calls.push("processes");
            self.inner.processes()
        }
        fn tree(&mut self, roots: &[u32]) -> Vec<ProcInfo> {
            self.calls.push("tree");
            self.inner.tree(roots)
        }
        fn usage(&mut self, pids: &[u32]) -> HashMap<u32, ProcUsage> {
            self.calls.push(if pids.is_empty() {
                "usage-of-nothing"
            } else {
                "usage"
            });
            self.inner.usage(pids)
        }
    }

    #[test]
    fn with_no_agent_panes_only_the_whole_computer_is_read_and_only_at_a_point() {
        let mut probe = Counting {
            inner: Fake {
                asked: vec![],
                step: 0,
            },
            calls: vec![],
        };
        let (reading, _) = collect_reading(&mut probe, &[], true);
        assert_eq!(probe.calls, ["totals", "usage-of-nothing"]);
        assert!(reading.totals.is_some() && reading.table.is_empty());
        probe.calls.clear();
        // between points there is nothing to read at all
        collect_reading(&mut probe, &[], false);
        assert_eq!(probe.calls, ["usage-of-nothing"]);
    }

    #[test]
    fn a_day_whose_midnight_is_skipped_by_the_clocks_begins_when_the_clocks_resume() {
        use chrono::TimeZone;
        use switchyard_intake::usage::OffsetZone;
        // UTC+2 until the clocks jump from 23:59 to 01:00 (UTC+3), as in Beirut
        let jump = Utc.with_ymd_and_hms(2026, 3, 28, 22, 0, 0).unwrap();
        let zone = OffsetZone::new("skip", move |t| if t < jump { 2 * 3600 } else { 3 * 3600 });
        let day_start =
            |minutes: i64| day_start_in(&zone, jump + chrono::Duration::minutes(minutes));
        // every point of the day has the same start
        assert_eq!(day_start(0), jump);
        assert_eq!(day_start(30), jump);
        assert_eq!(day_start(600), jump);
    }

    #[test]
    fn the_status_has_the_shape_of_the_contract() {
        let mut fake = Fake {
            asked: vec![],
            step: 0,
        };
        let mut inner = Inner {
            sampler: Sampler::new(Duration::from_secs(10), Utc::now()),
            folders: HashMap::new(),
            panes: Vec::new(),
        };
        let base = Instant::now();
        let wall = Utc::now();
        for i in 0..3u64 {
            let (reading, _) = collect_reading(&mut fake, &[("s1".into(), 100)], true);
            let tick = Tick {
                mono: base + Duration::from_secs(10 * i),
                wall: wall + chrono::Duration::seconds(10 * i as i64),
                day_start: local_midnight(wall),
            };
            inner.sampler.ingest(tick, reading);
        }
        inner.folders.insert(
            "s1".into(),
            Folder {
                bytes: Some(1900),
                measured_at: Instant::now(),
                running: false,
            },
        );
        let json =
            serde_json::to_value(build_status(&inner, MachinePeriod::Hour, Some(5))).unwrap();
        let keys = |v: &Value| {
            let mut k: Vec<String> = v.as_object().unwrap().keys().cloned().collect();
            k.sort();
            k
        };
        assert_eq!(
            keys(&json),
            [
                "cores",
                "disk_free_bytes",
                "history",
                "interval_seconds",
                "memory_total_bytes",
                "sessions",
                "today"
            ]
        );
        assert_eq!(json["interval_seconds"], 10);
        let point = &json["history"][1];
        assert_eq!(keys(point), ["at", "sessions", "total"]);
        let load = [
            "cpu_percent",
            "disk_bytes_per_second",
            "memory_bytes",
            "network_bytes_per_second",
        ];
        assert_eq!(keys(&point["total"]), load);
        assert_eq!(keys(&point["sessions"]["s1"]), load);
        assert!(point["total"]["cpu_percent"].is_f64());
        assert!(point["total"]["memory_bytes"].is_u64());
        let session = &json["sessions"][0];
        assert_eq!(
            keys(session),
            ["folder_bytes", "process_count", "processes", "session_id"]
        );
        assert_eq!(session["folder_bytes"], 1900);
        assert_eq!(session["process_count"], 2);
        assert_eq!(
            keys(&session["processes"][0]),
            ["count", "cpu_percent", "memory_bytes", "name"]
        );
        assert_eq!(
            keys(&json["today"]),
            [
                "agents_written_bytes",
                "busiest_at",
                "busiest_cpu_percent",
                "peak_memory_bytes",
                "since"
            ]
        );
        assert!(json["history"][0]["at"].is_string());
    }

    #[test]
    fn before_the_first_sample_the_history_is_empty_and_today_is_null() {
        let inner = Inner {
            sampler: Sampler::new(Duration::from_secs(10), Utc::now()),
            folders: HashMap::new(),
            panes: Vec::new(),
        };
        let json = serde_json::to_value(build_status(&inner, MachinePeriod::Day, None)).unwrap();
        assert_eq!(json["history"], serde_json::json!([]));
        assert!(json["today"].is_null());
        assert!(json["disk_free_bytes"].is_null());
    }

    /// The real probe of this platform sees a busy child of this test: its tree, its processor
    /// time and a plausible share of the computer.
    #[test]
    fn the_real_probe_sees_a_busy_child_process() {
        let mut child = std::process::Command::new("sh")
            .args(["-c", "while :; do :; done"])
            .spawn()
            .unwrap();
        let me = std::process::id();
        let mut probe = probe::system_probe();
        let mut sampler = Sampler::new(Duration::from_secs(4), Utc::now());
        let wall = Utc::now();
        let mut last = None;
        let begin = Instant::now();
        for _ in 0..2 {
            let (reading, taken) = collect_reading(&mut *probe, &[("me".into(), me)], true);
            assert!(reading.totals.unwrap().cores > 0);
            assert!(reading.totals.unwrap().memory_total > 0);
            assert!(reading.totals.unwrap().cpu_total_ticks > 0);
            let pids = &reading.sessions[0].1;
            assert!(pids.contains(&me));
            assert!(pids.contains(&child.id()), "child missing from {pids:?}");
            let tick = Tick {
                mono: taken,
                wall: wall + chrono::Duration::from_std(begin.elapsed()).unwrap(),
                day_start: local_midnight(wall),
            };
            last = sampler.ingest(tick, reading);
            std::thread::sleep(Duration::from_millis(1500));
        }
        let _ = child.kill();
        let _ = child.wait();
        let point = last.expect("the second reading makes a point");
        let load = point.sessions["me"];
        let cpu = load.cpu_percent.expect("cpu of our own processes is known");
        let cores = f64::from(system_cores());
        // one busy loop is about one core's worth of the computer
        assert!(cpu > 20.0 / cores, "cpu {cpu}% of {cores} cores");
        assert!(cpu <= 100.0);
        assert!(load.memory_bytes.unwrap() > 0);
        assert!(sampler.sessions()[0].process_count >= 2);
    }

    /// A shell that starts one-second busy children back to back: no single process lives
    /// across two readings, yet the work must be there. Compared with what the kernel says
    /// the shell and its collected children used, so a loaded machine does not make it flaky.
    #[test]
    fn short_lived_busy_children_are_not_lost() {
        fn children_cpu() -> f64 {
            // SAFETY: `ru` is a valid out-parameter.
            let mut ru: libc::rusage = unsafe { std::mem::zeroed() };
            unsafe { libc::getrusage(libc::RUSAGE_CHILDREN, &mut ru) };
            let t = |v: libc::timeval| v.tv_sec as f64 + v.tv_usec as f64 / 1e6;
            t(ru.ru_utime) + t(ru.ru_stime)
        }
        let busy = if std::process::Command::new("perl")
            .arg("-v")
            .stdout(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
        {
            "perl -e '$t = time + 1; 1 while time < $t'"
        } else {
            "i=0; while [ $i -lt 400000 ]; do i=$((i+1)); done"
        };
        let script = format!("while :; do {busy}; done");
        let before = children_cpu();
        let began = Instant::now();
        let mut shell = std::process::Command::new("sh")
            .args(["-c", &script])
            .spawn()
            .unwrap();
        let mut probe = probe::system_probe();
        let mut sampler = Sampler::new(Duration::from_secs(4), Utc::now());
        let panes = [("loop".to_string(), shell.id())];
        let wall = Utc::now();
        let mut cores_seconds = 0.0;
        let mut covered = 0.0;
        let step = sampler.step();
        let cores = f64::from(system_cores());
        for n in 0..16u32 {
            let whole = n.is_multiple_of(sampler::STEPS_PER_POINT);
            let (reading, taken) = collect_reading(&mut *probe, &panes, whole);
            let tick = Tick {
                mono: taken,
                wall: wall + chrono::Duration::from_std(began.elapsed()).unwrap(),
                day_start: local_midnight(wall),
            };
            if let Some(point) = sampler.ingest(tick, reading) {
                let cpu = point.sessions["loop"].cpu_percent.expect("cpu is known");
                cores_seconds += cpu / 100.0 * cores * 4.0;
                covered += 4.0;
            }
            std::thread::sleep(step);
        }
        let ran = began.elapsed().as_secs_f64();
        let _ = shell.kill();
        let _ = shell.wait();
        let truth = (children_cpu() - before) / ran;
        let seen = cores_seconds / covered;
        println!("seen {seen:.2} cores, the kernel says {truth:.2}");
        assert!(covered >= 8.0, "only {covered} s covered by points");
        if truth > 0.3 {
            assert!(
                seen > 0.7 * truth && seen < 1.15 * truth,
                "seen {seen:.2} cores, the kernel says {truth:.2}"
            );
        }
        // and a loop of full-core children is about one core
        assert!(seen > 0.1, "{seen}");
    }

    /// Prints what the sampling costs with five busy-looking sessions of 30 processes each:
    /// `cargo test -p switchyard-core machine::tests::cost -- --ignored --nocapture`.
    #[test]
    #[ignore = "a measurement, not a check"]
    fn cost_of_sampling() {
        fn cpu_seconds() -> f64 {
            // SAFETY: `ru` is a valid out-parameter.
            let mut ru: libc::rusage = unsafe { std::mem::zeroed() };
            unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut ru) };
            let t = |v: libc::timeval| v.tv_sec as f64 + v.tv_usec as f64 / 1e6;
            t(ru.ru_utime) + t(ru.ru_stime)
        }
        let mut shells: Vec<std::process::Child> = (0..5)
            .map(|_| {
                std::process::Command::new("sh")
                    .args(["-c", "for i in $(seq 29); do sleep 600 & done; wait"])
                    .spawn()
                    .unwrap()
            })
            .collect();
        std::thread::sleep(Duration::from_secs(1));
        let panes: Vec<(String, u32)> = shells
            .iter()
            .enumerate()
            .map(|(i, c)| (format!("s{i}"), c.id()))
            .collect();
        let mut probe = probe::system_probe();
        let mut sampler = Sampler::new(Duration::from_secs(10), Utc::now());
        let wall = Utc::now();
        let begin = Instant::now();
        let (mut steps, mut whole_steps) = (0.0, 0.0);
        let (mut step_cost, mut whole_cost) = (0.0, 0.0);
        let n = 31u32;
        for i in 0..n {
            let whole = i.is_multiple_of(sampler::STEPS_PER_POINT);
            let before = cpu_seconds();
            let (reading, taken) = collect_reading(&mut *probe, &panes, whole);
            let tick = Tick {
                mono: taken,
                wall: wall + chrono::Duration::from_std(begin.elapsed()).unwrap(),
                day_start: local_midnight(wall),
            };
            sampler.ingest(tick, reading);
            let cost = cpu_seconds() - before;
            if i > 0 {
                if whole {
                    whole_steps += 1.0;
                    whole_cost += cost;
                } else {
                    steps += 1.0;
                    step_cost += cost;
                }
            }
            std::thread::sleep(sampler.step());
        }
        for c in &mut shells {
            let _ = c.kill();
            let _ = c.wait();
        }
        // one point = four plain steps and one whole-computer step
        let per_point = step_cost / steps * 4.0 + whole_cost / whole_steps;
        println!(
            "plain step {:.1} ms, whole step {:.1} ms; {:.1} ms per 10 s = {:.3} % of one core",
            step_cost / steps * 1000.0,
            whole_cost / whole_steps * 1000.0,
            per_point * 1000.0,
            per_point / 10.0 * 100.0
        );
    }
}
