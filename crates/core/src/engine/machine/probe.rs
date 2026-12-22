//! What the platform tells about the computer and its processes. The arithmetic (rates, shares,
//! history) lives in `sampler` and only sees these plain readings, so it can be tested with
//! invented ones.

use std::collections::HashMap;
use std::time::Instant;

/// Whole-computer counters. Everything but `memory_used` is cumulative.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Totals {
    pub cores: u32,
    pub cpu_busy_ticks: u64,
    pub cpu_total_ticks: u64,
    pub memory_used: u64,
    pub memory_total: u64,
    /// Bytes read plus written on the physical disks.
    pub disk_bytes: Option<u64>,
    /// Bytes received plus sent on the real network interfaces (not loopback).
    pub network_bytes: Option<u64>,
}

/// One row of the process table. `start_unix_micros` is the start time: it stays the same for
/// the life of a process and tells two processes with the same pid apart.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcInfo {
    pub pid: u32,
    pub ppid: u32,
    pub start_unix_micros: u64,
    pub name: String,
}

/// A cumulative network counter and the moment it was read (nettop answers seconds late).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NetCounter {
    pub bytes: u64,
    pub at: Instant,
}

/// Cumulative counters of one process. `None` means the system did not tell.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ProcUsage {
    /// Processor time of the process itself.
    pub cpu_nanos: Option<u64>,
    /// Processor time of the children it has already collected (and, through them, of their
    /// descendants). Work of short-lived children only shows up here.
    pub child_cpu_nanos: Option<u64>,
    pub memory_bytes: Option<u64>,
    pub disk_bytes: Option<u64>,
    pub disk_written_bytes: Option<u64>,
    pub network: Option<NetCounter>,
}

pub trait Probe: Send {
    fn totals(&mut self) -> Totals;
    fn processes(&mut self) -> Vec<ProcInfo>;
    /// The processes at or below `roots`. A platform that can find children cheaply returns
    /// just those; the default reads the whole table.
    fn tree(&mut self, _roots: &[u32]) -> Vec<ProcInfo> {
        self.processes()
    }
    /// Counters for the wanted pids. A pid that ended in the meantime is simply missing.
    fn usage(&mut self, pids: &[u32]) -> HashMap<u32, ProcUsage>;
}

/// The probe of the platform Core runs on.
pub fn system_probe() -> Box<dyn Probe> {
    #[cfg(target_os = "macos")]
    {
        Box::new(super::macos::MacProbe::new())
    }
    #[cfg(target_os = "linux")]
    {
        Box::new(super::linux::LinuxProbe::new())
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        Box::new(NoProbe)
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
struct NoProbe;
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
impl Probe for NoProbe {
    fn totals(&mut self) -> Totals {
        Totals::default()
    }
    fn processes(&mut self) -> Vec<ProcInfo> {
        Vec::new()
    }
    fn usage(&mut self, _: &[u32]) -> HashMap<u32, ProcUsage> {
        HashMap::new()
    }
}

/// Every pid at or below `roots` in the parent links. A process whose recorded start differs
/// from the one the root was seen with is a reused pid and does not count. Parent links of a
/// reused pid are likewise only followed when the child started after its parent.
pub fn descendants(table: &[ProcInfo], roots: &[u32]) -> Vec<u32> {
    let mut children: HashMap<u32, Vec<&ProcInfo>> = HashMap::new();
    for p in table {
        if p.pid != p.ppid {
            children.entry(p.ppid).or_default().push(p);
        }
    }
    let by_pid: HashMap<u32, &ProcInfo> = table.iter().map(|p| (p.pid, p)).collect();
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut stack: Vec<u32> = roots
        .iter()
        .copied()
        .filter(|r| by_pid.contains_key(r))
        .collect();
    while let Some(pid) = stack.pop() {
        if !seen.insert(pid) {
            continue;
        }
        out.push(pid);
        let parent_start = by_pid[&pid].start_unix_micros;
        for child in children.get(&pid).into_iter().flatten() {
            // a "child" that began before its parent is a pid that was reused after the real
            // parent ended
            if child.start_unix_micros >= parent_start {
                stack.push(child.pid);
            }
        }
    }
    out.sort_unstable();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(pid: u32, ppid: u32, start: u64, name: &str) -> ProcInfo {
        ProcInfo {
            pid,
            ppid,
            start_unix_micros: start,
            name: name.into(),
        }
    }

    #[test]
    fn collects_the_agent_process_and_everything_below_it() {
        let table = vec![
            p(1, 0, 1, "init"),
            p(100, 1, 10, "bash"),
            p(101, 100, 11, "claude"),
            p(102, 101, 12, "cargo"),
            p(103, 102, 13, "rustc"),
            p(200, 1, 20, "other"),
        ];
        assert_eq!(descendants(&table, &[100]), vec![100, 101, 102, 103]);
        assert!(descendants(&table, &[999]).is_empty());
    }

    #[test]
    fn a_reused_pid_that_started_before_its_parent_is_not_a_child() {
        // 150 claims 100 as its parent but began before 100 did: the pid of the real parent was
        // reused by 100
        let table = vec![p(100, 1, 50, "bash"), p(150, 100, 40, "stale")];
        assert_eq!(descendants(&table, &[100]), vec![100]);
    }

    #[test]
    fn a_parent_cycle_does_not_loop() {
        let table = vec![p(2, 3, 5, "a"), p(3, 2, 5, "b")];
        assert_eq!(descendants(&table, &[2]), vec![2, 3]);
    }
}
