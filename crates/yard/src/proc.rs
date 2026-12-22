//! Process tables, and the tracker that finds what an agent CLI leaves behind.
//!
//! A CLI can leave processes running when it is stopped (Codex leaves its running command; Claude
//! does after SIGKILL). Linux: `yard run` is a child subreaper, so every orphan becomes its child
//! and is found. macOS has no subreaper: the descendants are recorded every couple of seconds and
//! once more at stop, and each is signalled only while its pid still has the recorded start time.

use std::collections::{HashMap, HashSet};

pub type Pid = i32;

/// Start times of one process, read twice, differ by this much at most (Linux derives them from
/// the boot time, which can move by a second).
const START_TOLERANCE_MICROS: u64 = 2_000_000;

/// One row of the process table. Zombies are not listed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProcRow {
    pub pid: Pid,
    pub ppid: Pid,
    pub pgid: Pid,
    /// Unix microseconds, as the machine screen reports it.
    pub start_micros: u64,
}

/// The start time of `pid` in Unix microseconds; `None` when it does not exist or is a zombie.
pub fn start_time(pid: Pid) -> Option<u64> {
    row(pid).map(|r| r.start_micros)
}

pub fn same_start(a: u64, b: u64) -> bool {
    a.abs_diff(b) < START_TOLERANCE_MICROS
}

#[cfg(target_os = "linux")]
mod sys {
    use super::{Pid, ProcRow};

    fn ticks_per_second() -> u64 {
        // SAFETY: sysconf has no preconditions.
        let t = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
        if t > 0 {
            t as u64
        } else {
            100
        }
    }

    fn boot_secs() -> Option<u64> {
        std::fs::read_to_string("/proc/stat")
            .ok()?
            .lines()
            .find_map(|l| l.strip_prefix("btime "))?
            .trim()
            .parse()
            .ok()
    }

    /// `/proc/<pid>/stat`: the name is in parentheses and may hold spaces and parentheses itself.
    pub fn parse_stat(pid: Pid, text: &str, boot: u64, tps: u64) -> Option<ProcRow> {
        let rest = &text[text.rfind(')')? + 1..];
        let f: Vec<&str> = rest.split_whitespace().collect();
        // f[0] is the state (field 3 of the file)
        if f.first()? == &"Z" || f.first()? == &"X" {
            return None;
        }
        let ppid = f.get(1)?.parse().ok()?;
        let pgid = f.get(2)?.parse().ok()?;
        let ticks: u64 = f.get(19)?.parse().ok()?;
        Some(ProcRow {
            pid,
            ppid,
            pgid,
            start_micros: boot * 1_000_000 + ticks * 1_000_000 / tps,
        })
    }

    pub fn row(pid: Pid) -> Option<ProcRow> {
        let text = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        parse_stat(pid, &text, boot_secs()?, ticks_per_second())
    }

    /// Finished children of `parent` that nobody has collected yet (the table leaves zombies out).
    pub fn zombie_children(parent: Pid) -> Vec<Pid> {
        let Ok(dir) = std::fs::read_dir("/proc") else {
            return Vec::new();
        };
        dir.filter_map(|e| {
            let pid: Pid = e.ok()?.file_name().to_str()?.parse().ok()?;
            let text = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
            let rest = &text[text.rfind(')')? + 1..];
            let mut f = rest.split_whitespace();
            (f.next()? == "Z" && f.next()?.parse::<Pid>().ok()? == parent).then_some(pid)
        })
        .collect()
    }

    pub fn table() -> Vec<ProcRow> {
        let (Some(boot), tps) = (boot_secs(), ticks_per_second()) else {
            return Vec::new();
        };
        let Ok(dir) = std::fs::read_dir("/proc") else {
            return Vec::new();
        };
        dir.filter_map(|e| {
            let pid: Pid = e.ok()?.file_name().to_str()?.parse().ok()?;
            let text = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
            parse_stat(pid, &text, boot, tps)
        })
        .collect()
    }
}

#[cfg(target_os = "macos")]
mod sys {
    use super::{Pid, ProcRow};
    use std::ffi::c_void;

    pub fn row(pid: Pid) -> Option<ProcRow> {
        let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
        let want = std::mem::size_of::<libc::proc_bsdinfo>() as i32;
        // SAFETY: `info` is `want` bytes.
        let got = unsafe {
            libc::proc_pidinfo(
                pid,
                libc::PROC_PIDTBSDINFO,
                0,
                (&mut info as *mut libc::proc_bsdinfo).cast::<c_void>(),
                want,
            )
        };
        // 5 is SZOMB: ended and waiting to be collected
        if got != want || info.pbi_status == 5 || info.pbi_pid as Pid != pid {
            return None;
        }
        Some(ProcRow {
            pid,
            ppid: info.pbi_ppid as Pid,
            pgid: info.pbi_pgid as Pid,
            start_micros: info.pbi_start_tvsec * 1_000_000 + info.pbi_start_tvusec,
        })
    }

    pub fn zombie_children(_parent: Pid) -> Vec<Pid> {
        Vec::new()
    }

    pub fn table() -> Vec<ProcRow> {
        // SAFETY: a null buffer asks for the size.
        let size = unsafe { libc::proc_listallpids(std::ptr::null_mut(), 0) };
        if size <= 0 {
            return Vec::new();
        }
        let mut pids = vec![0i32; size as usize + 64];
        // SAFETY: the buffer is `pids.len() * 4` bytes.
        let got =
            unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), (pids.len() * 4) as i32) };
        if got <= 0 {
            return Vec::new();
        }
        pids.truncate(got as usize);
        pids.into_iter()
            .filter(|p| *p > 0)
            .filter_map(row)
            .collect()
    }
}

pub fn row(pid: Pid) -> Option<ProcRow> {
    sys::row(pid)
}

pub fn table() -> Vec<ProcRow> {
    sys::table()
}

/// Finds what a CLI left behind.
pub trait Tracker {
    /// Looks at the process table and remembers every descendant of the CLI.
    fn refresh(&mut self);
    /// Remembered processes that are still the same process and alive, apart from the CLI itself.
    fn survivors(&self) -> Vec<Pid>;
    /// Sends `sig` to every survivor, each only if it still has the start time that was recorded
    /// (a pid that was reused by another process is left alone).
    fn signal(&self, sig: i32);
}

struct Seen {
    start: u64,
    pgid: Pid,
}

/// Remembers descendants by looking at the process table. Used on macOS, and on Linux next to the
/// subreaper (a descendant that changed its session is still found by its parent).
pub struct SnapshotTracker {
    root: Pid,
    /// With a subreaper, orphans of the CLI become children of this process.
    adopted_by: Option<Pid>,
    seen: HashMap<Pid, Seen>,
}

impl SnapshotTracker {
    pub fn new(root: Pid) -> Self {
        Self {
            root,
            adopted_by: None,
            seen: HashMap::new(),
        }
    }

    pub fn with_subreaper(root: Pid, subreaper: Pid) -> Self {
        Self {
            adopted_by: Some(subreaper),
            ..Self::new(root)
        }
    }

    /// The process group of a survivor, as recorded, if it is still verified.
    pub fn group_of(&self, pid: Pid) -> Option<Pid> {
        self.seen.get(&pid).map(|s| s.pgid)
    }
}

impl Tracker for SnapshotTracker {
    fn refresh(&mut self) {
        if let Some(me) = self.adopted_by {
            for zombie in sys::zombie_children(me)
                .into_iter()
                .filter(|p| *p != self.root)
            {
                reap(zombie);
            }
        }
        // Forget what ended, so the record does not grow all session long; collect our zombies.
        self.seen.retain(|pid, seen| {
            reap(*pid);
            row(*pid).is_some_and(|r| same_start(r.start_micros, seen.start))
        });
        let rows = table();
        let mut children: HashMap<Pid, Vec<&ProcRow>> = HashMap::new();
        for r in &rows {
            children.entry(r.ppid).or_default().push(r);
        }
        let mut queue: Vec<Pid> = vec![self.root];
        if let Some(me) = self.adopted_by {
            // Everything that became our child, except the CLI, came from the CLI's tree.
            queue.extend(
                children
                    .get(&me)
                    .into_iter()
                    .flatten()
                    .map(|r| r.pid)
                    .filter(|p| *p != self.root),
            );
        }
        let mut visited: HashSet<Pid> = HashSet::new();
        while let Some(pid) = queue.pop() {
            if !visited.insert(pid) {
                continue;
            }
            for child in children.get(&pid).into_iter().flatten() {
                queue.push(child.pid);
            }
            if pid == self.root {
                continue;
            }
            if let Some(r) = rows.iter().find(|r| r.pid == pid) {
                self.seen.insert(
                    pid,
                    Seen {
                        start: r.start_micros,
                        pgid: r.pgid,
                    },
                );
            }
        }
    }

    fn survivors(&self) -> Vec<Pid> {
        self.seen
            .iter()
            .filter(|(pid, seen)| {
                // A zombie of ours (subreaper) is collected here so it does not count.
                reap(**pid);
                row(**pid).is_some_and(|r| same_start(r.start_micros, seen.start))
            })
            .map(|(pid, _)| *pid)
            .collect()
    }

    fn signal(&self, sig: i32) {
        for (pid, seen) in &self.seen {
            signal_verified(*pid, seen.start, sig);
        }
    }
}

/// Collects `pid` if it is a finished child of ours. Not an error when it is not.
pub fn reap(pid: Pid) {
    let mut status = 0;
    // SAFETY: waitpid on a pid with a valid out pointer; ECHILD for a process that is not ours.
    unsafe { libc::waitpid(pid, &mut status, libc::WNOHANG) };
}

/// Linux: this process adopts the orphans of everything it starts, so they can be found and
/// ended. Call it before the CLI is started. Elsewhere there is nothing to do.
pub fn become_subreaper() {
    #[cfg(target_os = "linux")]
    // SAFETY: prctl with PR_SET_CHILD_SUBREAPER takes an integer flag.
    unsafe {
        libc::prctl(libc::PR_SET_CHILD_SUBREAPER, 1, 0, 0, 0);
    }
}

/// The tracker for this platform (`become_subreaper` was called before the CLI started).
pub fn tracker_for(root: Pid) -> Box<dyn Tracker> {
    #[cfg(target_os = "linux")]
    {
        // SAFETY: getpid has no preconditions.
        Box::new(SnapshotTracker::with_subreaper(root, unsafe {
            libc::getpid()
        }))
    }
    #[cfg(not(target_os = "linux"))]
    {
        Box::new(SnapshotTracker::new(root))
    }
}

/// Signals one process, only while it is still the process that was recorded.
pub fn signal_verified(pid: Pid, start: u64, sig: i32) -> bool {
    match row(pid) {
        Some(r) if same_start(r.start_micros, start) => {
            // SAFETY: plain kill(2) of a pid whose identity was just checked.
            unsafe { libc::kill(pid, sig) == 0 }
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn our_own_process_is_in_the_table_with_a_sane_start_time() {
        let me = std::process::id() as Pid;
        let r = row(me).expect("own row");
        assert_eq!(r.pid, me);
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_micros() as u64;
        assert!(r.start_micros <= now + 2_000_000 && now - r.start_micros < 86_400_000_000);
        assert!(table().iter().any(|r| r.pid == me));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_name_with_spaces_and_parentheses_does_not_shift_the_fields() {
        let stat = "123 (my (odd) name) S 1 77 77 0 -1 4194560 0 0 0 0 0 0 0 0 20 0 1 0 5000 0 0";
        let r = sys::parse_stat(123, stat, 1_000, 100).unwrap();
        assert_eq!((r.ppid, r.pgid), (1, 77));
        assert_eq!(r.start_micros, 1_000 * 1_000_000 + 50 * 1_000_000);
        assert!(sys::parse_stat(123, &stat.replace(" S ", " Z "), 1_000, 100).is_none());
    }
}
