//! Linux: /proc and /sys, and the TCP counters of the agents' own sockets through
//! NETLINK_SOCK_DIAG matched by inode to /proc/<pid>/fd. UDP (QUIC) is not covered.

use super::probe::{NetCounter, Probe, ProcInfo, ProcUsage, Totals};
use super::procfs::*;
use std::collections::HashMap;
use std::time::Instant;

pub struct LinuxProbe {
    ticks_per_second: u64,
    page_size: u64,
    boot_unix_secs: u64,
}

fn read(path: &str) -> Option<String> {
    std::fs::read_to_string(path).ok()
}

impl LinuxProbe {
    pub fn new() -> Self {
        // SAFETY: sysconf has no preconditions.
        let (tps, page) = unsafe {
            (
                libc::sysconf(libc::_SC_CLK_TCK),
                libc::sysconf(libc::_SC_PAGESIZE),
            )
        };
        Self {
            ticks_per_second: tps.max(1) as u64,
            page_size: page.max(4096) as u64,
            boot_unix_secs: read("/proc/stat")
                .and_then(|s| parse_boot_time(&s))
                .unwrap_or(0),
        }
    }
}

/// One process, with the start time the probe reports for it.
pub(super) fn process_info(pid: u32) -> Option<ProcInfo> {
    let probe = LinuxProbe::new();
    let stat = parse_pid_stat(&read(&format!("/proc/{pid}/stat"))?)?;
    Some(proc_info(
        &stat,
        probe.boot_unix_secs,
        probe.ticks_per_second,
    ))
}

/// Every TCP socket's inode with its byte counters, or `None` when the kernel refuses.
fn tcp_bytes_by_inode() -> Option<HashMap<u64, u64>> {
    // SAFETY: plain socket calls on a descriptor owned here and closed below.
    unsafe {
        let fd = libc::socket(
            libc::AF_NETLINK,
            libc::SOCK_RAW | libc::SOCK_CLOEXEC,
            4, // NETLINK_SOCK_DIAG
        );
        if fd < 0 {
            return None;
        }
        let timeout = libc::timeval {
            tv_sec: 2,
            tv_usec: 0,
        };
        libc::setsockopt(
            fd,
            libc::SOL_SOCKET,
            libc::SO_RCVTIMEO,
            (&timeout as *const libc::timeval).cast(),
            std::mem::size_of::<libc::timeval>() as u32,
        );
        let mut addr: libc::sockaddr_nl = std::mem::zeroed();
        addr.nl_family = libc::AF_NETLINK as u16;
        let mut all = Vec::new();
        let mut ok = true;
        for family in [libc::AF_INET as u8, libc::AF_INET6 as u8] {
            let req = sock_diag_request(family, 1);
            let sent = libc::sendto(
                fd,
                req.as_ptr().cast(),
                req.len(),
                0,
                (&addr as *const libc::sockaddr_nl).cast(),
                std::mem::size_of::<libc::sockaddr_nl>() as u32,
            );
            if sent < 0 {
                ok = false;
                break;
            }
            let mut finished = false;
            let mut buf = vec![0u8; 256 * 1024];
            while !finished {
                let n = libc::recv(fd, buf.as_mut_ptr().cast(), buf.len(), 0);
                if n <= 0 {
                    ok = false;
                    break;
                }
                // a datagram may end without the DONE message; it is the last one then
                finished = parse_sock_diag(&buf[..n as usize], &mut all);
            }
            if !ok {
                break;
            }
        }
        libc::close(fd);
        if !ok {
            return None;
        }
        let mut map: HashMap<u64, u64> = HashMap::new();
        for (inode, bytes) in all {
            map.insert(inode, bytes);
        }
        Some(map)
    }
}

/// Sum over the process's sockets; `None` when its descriptors cannot be listed.
fn process_tcp_bytes(pid: u32, sockets: &HashMap<u64, u64>) -> Option<u64> {
    let mut total = 0u64;
    for entry in std::fs::read_dir(format!("/proc/{pid}/fd")).ok()? {
        let Ok(entry) = entry else { continue };
        let Ok(target) = std::fs::read_link(entry.path()) else {
            continue;
        };
        if let Some(inode) = target.to_str().and_then(socket_inode) {
            total = total.saturating_add(sockets.get(&inode).copied().unwrap_or(0));
        }
    }
    Some(total)
}

impl Probe for LinuxProbe {
    fn totals(&mut self) -> Totals {
        let cpu = read("/proc/stat")
            .and_then(|s| parse_cpu(&s))
            .unwrap_or((0, 0));
        let mem = read("/proc/meminfo")
            .and_then(|s| parse_meminfo(&s))
            .unwrap_or((super::system_memory(), 0));
        totals_from(
            super::system_cores(),
            cpu,
            mem,
            read("/proc/diskstats").map(|s| parse_diskstats(&s)),
            read("/proc/net/dev").map(|s| parse_net_dev(&s)),
        )
    }

    fn processes(&mut self) -> Vec<ProcInfo> {
        let Ok(dir) = std::fs::read_dir("/proc") else {
            return Vec::new();
        };
        dir.flatten()
            .filter(|e| {
                e.file_name()
                    .to_str()
                    .is_some_and(|n| n.bytes().all(|b| b.is_ascii_digit()))
            })
            .filter_map(|e| {
                let text = std::fs::read_to_string(e.path().join("stat")).ok()?;
                let stat = parse_pid_stat(&text)?;
                Some(proc_info(&stat, self.boot_unix_secs, self.ticks_per_second))
            })
            .collect()
    }

    fn usage(&mut self, pids: &[u32]) -> HashMap<u32, ProcUsage> {
        if pids.is_empty() {
            return HashMap::new();
        }
        let sockets = tcp_bytes_by_inode();
        let at = Instant::now();
        let mut out = HashMap::new();
        for &pid in pids {
            let Some(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat"))
                .ok()
                .and_then(|t| parse_pid_stat(&t))
            else {
                continue; // ended
            };
            let io = read(&format!("/proc/{pid}/io")).and_then(|t| parse_pid_io(&t));
            out.insert(
                pid,
                ProcUsage {
                    child_cpu_nanos: Some(stat.child_ticks * 1_000_000_000 / self.ticks_per_second),
                    cpu_nanos: Some(stat.cpu_ticks * 1_000_000_000 / self.ticks_per_second),
                    memory_bytes: read(&format!("/proc/{pid}/statm"))
                        .and_then(|t| parse_statm_private(&t, self.page_size)),
                    disk_bytes: io.map(|(r, w)| r.saturating_add(w)),
                    disk_written_bytes: io.map(|(_, w)| w),
                    network: sockets
                        .as_ref()
                        .and_then(|s| process_tcp_bytes(pid, s))
                        .map(|bytes| NetCounter { bytes, at }),
                },
            );
        }
        out
    }
}
