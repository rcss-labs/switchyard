//! Parsers for Linux's /proc and /sys text files. Platform independent so they are tested on
//! every system from fixture text.

use super::probe::{ProcInfo, Totals};

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub struct StatLine {
    pub pid: u32,
    pub name: String,
    pub ppid: u32,
    /// utime + stime, in clock ticks.
    pub cpu_ticks: u64,
    /// cutime + cstime: time of the children it has collected, in clock ticks.
    pub child_ticks: u64,
    /// Start time in clock ticks since boot.
    pub start_ticks: u64,
}

/// `/proc/<pid>/stat`. The name sits in parentheses and may contain spaces and parentheses, so
/// the fields are counted from the last `)`.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub fn parse_pid_stat(text: &str) -> Option<StatLine> {
    let open = text.find('(')?;
    let close = text.rfind(')')?;
    let pid = text[..open].trim().parse().ok()?;
    let name = text[open + 1..close].to_string();
    // fields after the name, starting with `state` (field 3)
    let rest: Vec<&str> = text[close + 1..].split_whitespace().collect();
    if matches!(rest.first(), Some(&"Z" | &"X")) {
        return None; // ended, only waiting to be collected: its counters are gone
    }
    let field = |n: usize| rest.get(n - 3)?.parse::<u64>().ok();
    Some(StatLine {
        pid,
        name,
        ppid: field(4)? as u32,
        cpu_ticks: field(14)?.checked_add(field(15)?)?,
        // these two are signed in the kernel's format but never negative in practice
        child_ticks: field(16)?.checked_add(field(17)?)?,
        start_ticks: field(22)?,
    })
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub fn proc_info(stat: &StatLine, boot_unix_secs: u64, ticks_per_second: u64) -> ProcInfo {
    let tps = ticks_per_second.max(1);
    ProcInfo {
        pid: stat.pid,
        ppid: stat.ppid,
        start_unix_micros: boot_unix_secs * 1_000_000 + stat.start_ticks * 1_000_000 / tps,
        name: stat.name.clone(),
    }
}

/// `btime` of `/proc/stat`: when the system booted, in unix seconds.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub fn parse_boot_time(stat: &str) -> Option<u64> {
    stat.lines()
        .find_map(|l| l.strip_prefix("btime "))?
        .trim()
        .parse()
        .ok()
}

/// The first line of `/proc/stat`: (busy ticks, total ticks). Idle and iowait count as idle.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub fn parse_cpu(stat: &str) -> Option<(u64, u64)> {
    let line = stat.lines().find(|l| l.starts_with("cpu "))?;
    let v: Vec<u64> = line
        .split_whitespace()
        .skip(1)
        .filter_map(|f| f.parse().ok())
        .collect();
    if v.len() < 4 {
        return None;
    }
    // user nice system idle iowait irq softirq steal; guest time is already inside user
    let total: u64 = v.iter().take(8).sum();
    let idle = v[3] + v.get(4).copied().unwrap_or(0);
    Some((total.saturating_sub(idle), total))
}

/// (total bytes, bytes in use) from `/proc/meminfo`; in use is total minus available.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub fn parse_meminfo(text: &str) -> Option<(u64, u64)> {
    let kib = |key: &str| -> Option<u64> {
        let line = text.lines().find(|l| l.starts_with(key))?;
        Some(line.split_whitespace().nth(1)?.parse::<u64>().ok()? * 1024)
    };
    let total = kib("MemTotal:")?;
    let available = kib("MemAvailable:")?;
    Some((total, total.saturating_sub(available)))
}

/// A whole disk, not a partition of one and not a device stacked on other devices (which would
/// count the same bytes twice).
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub fn is_whole_disk(name: &str) -> bool {
    let digits_end = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit());
    if ["loop", "ram", "dm-", "md", "zram", "sr", "fd", "nbd", "zd"]
        .iter()
        .any(|p| name.starts_with(p))
    {
        return false;
    }
    for prefix in ["nvme", "mmcblk"] {
        if let Some(rest) = name.strip_prefix(prefix) {
            // nvme0n1 is a disk, nvme0n1p1 a partition; mmcblk0 a disk, mmcblk0p1 a partition
            return !rest.contains('p');
        }
    }
    for prefix in ["sd", "vd", "xvd", "hd"] {
        if let Some(rest) = name.strip_prefix(prefix) {
            let letters = rest.trim_end_matches(|c: char| c.is_ascii_digit());
            let tail = &rest[letters.len()..];
            return !letters.is_empty()
                && letters.chars().all(|c| c.is_ascii_lowercase())
                && (tail.is_empty() || !digits_end(tail));
        }
    }
    false
}

/// Bytes read plus written on whole disks, from `/proc/diskstats` (sectors are always 512).
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub fn parse_diskstats(text: &str) -> u64 {
    text.lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            if !is_whole_disk(f.get(2)?) {
                return None;
            }
            let read: u64 = f.get(5)?.parse().ok()?;
            let written: u64 = f.get(9)?.parse().ok()?;
            Some((read + written) * 512)
        })
        .sum()
}

/// Bytes received plus sent on every interface but loopback, from `/proc/net/dev`.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub fn parse_net_dev(text: &str) -> u64 {
    text.lines()
        .filter_map(|l| {
            let (name, rest) = l.split_once(':')?;
            if name.trim() == "lo" {
                return None;
            }
            let f: Vec<u64> = rest
                .split_whitespace()
                .map(|v| v.parse().ok())
                .collect::<Option<_>>()?;
            Some(f.first()? + f.get(8)?)
        })
        .sum()
}

/// `(read, written)` bytes that reached storage, from `/proc/<pid>/io`.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub fn parse_pid_io(text: &str) -> Option<(u64, u64)> {
    let get = |key: &str| -> Option<u64> {
        text.lines()
            .find_map(|l| l.strip_prefix(key))?
            .trim()
            .parse()
            .ok()
    };
    Some((get("read_bytes:")?, get("write_bytes:")?))
}

/// Resident memory without the shared part, from `/proc/<pid>/statm` (pages).
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub fn parse_statm_private(text: &str, page_size: u64) -> Option<u64> {
    let mut f = text.split_whitespace().skip(1);
    let resident: u64 = f.next()?.parse().ok()?;
    let shared: u64 = f.next()?.parse().ok()?;
    Some(resident.saturating_sub(shared) * page_size)
}

/// The inode of a `socket:[12345]` link target.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub fn socket_inode(link: &str) -> Option<u64> {
    link.strip_prefix("socket:[")?
        .strip_suffix(']')?
        .parse()
        .ok()
}

/// The request that dumps every TCP socket of one family with its `tcp_info`.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub fn sock_diag_request(family: u8, seq: u32) -> Vec<u8> {
    const SOCK_DIAG_BY_FAMILY: u16 = 20;
    const NLM_F_REQUEST_DUMP: u16 = 0x1 | 0x300;
    const IPPROTO_TCP: u8 = 6;
    const INET_DIAG_INFO_EXT: u8 = 1 << (2 - 1);
    let mut m = Vec::with_capacity(72);
    m.extend_from_slice(&72u32.to_ne_bytes());
    m.extend_from_slice(&SOCK_DIAG_BY_FAMILY.to_ne_bytes());
    m.extend_from_slice(&NLM_F_REQUEST_DUMP.to_ne_bytes());
    m.extend_from_slice(&seq.to_ne_bytes());
    m.extend_from_slice(&0u32.to_ne_bytes());
    m.extend_from_slice(&[family, IPPROTO_TCP, INET_DIAG_INFO_EXT, 0]);
    m.extend_from_slice(&u32::MAX.to_ne_bytes()); // every state
    m.resize(72, 0); // the socket id: match all
    m
}

/// `(inode, bytes acknowledged + bytes received)` of every socket in a dump of
/// `sock_diag_request` answers. Returns whether the dump ended properly.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub fn parse_sock_diag(buf: &[u8], out: &mut Vec<(u64, u64)>) -> bool {
    const NLMSG_DONE: u16 = 3;
    const NLMSG_ERROR: u16 = 2;
    const INET_DIAG_INFO: u16 = 2;
    const DIAG_MSG: usize = 72;
    let u16_at = |b: &[u8], o: usize| Some(u16::from_ne_bytes(b.get(o..o + 2)?.try_into().ok()?));
    let u32_at = |b: &[u8], o: usize| Some(u32::from_ne_bytes(b.get(o..o + 4)?.try_into().ok()?));
    let u64_at = |b: &[u8], o: usize| Some(u64::from_ne_bytes(b.get(o..o + 8)?.try_into().ok()?));
    let mut at = 0;
    while at + 16 <= buf.len() {
        let (Some(len), Some(kind)) = (u32_at(buf, at), u16_at(buf, at + 4)) else {
            return false;
        };
        let len = len as usize;
        if len < 16 || at + len > buf.len() {
            return false;
        }
        match kind {
            NLMSG_DONE => return true,
            NLMSG_ERROR => return false,
            _ => {}
        }
        let body = &buf[at + 16..at + len];
        if body.len() >= DIAG_MSG {
            let inode = u64::from(u32_at(body, 68).unwrap_or(0));
            let mut bytes = None;
            let mut a = DIAG_MSG;
            while a + 4 <= body.len() {
                let alen = u16_at(body, a).unwrap_or(0) as usize;
                let atype = u16_at(body, a + 2).unwrap_or(0);
                if alen < 4 || a + alen > body.len() {
                    break;
                }
                let data = &body[a + 4..a + alen];
                if atype == INET_DIAG_INFO && data.len() >= 136 {
                    bytes = Some(
                        u64_at(data, 120)
                            .unwrap_or(0)
                            .saturating_add(u64_at(data, 128).unwrap_or(0)),
                    );
                }
                a += (alen + 3) & !3;
            }
            if let (true, Some(b)) = (inode != 0, bytes) {
                out.push((inode, b));
            }
        }
        at += (len + 3) & !3;
    }
    false
}

#[allow(dead_code)]
pub fn totals_from(
    cores: u32,
    cpu: (u64, u64),
    memory: (u64, u64),
    disk: Option<u64>,
    net: Option<u64>,
) -> Totals {
    Totals {
        cores,
        cpu_busy_ticks: cpu.0,
        cpu_total_ticks: cpu.1,
        memory_used: memory.1,
        memory_total: memory.0,
        disk_bytes: disk,
        network_bytes: net,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pid_stat_with_a_name_that_has_spaces_and_parentheses() {
        let line = "4242 (tmux: server (x)) S 1 4242 4242 0 -1 4194560 100 0 0 0 150 50 7 3 20 0 1 0 987654 1000 100 18446744073709551615";
        let s = parse_pid_stat(line).unwrap();
        assert_eq!(s.pid, 4242);
        assert_eq!(s.name, "tmux: server (x)");
        assert_eq!(s.ppid, 1);
        assert_eq!(s.cpu_ticks, 200);
        assert_eq!(s.child_ticks, 10);
        assert_eq!(s.start_ticks, 987654);
        let info = proc_info(&s, 1_700_000_000, 100);
        assert_eq!(
            info.start_unix_micros,
            1_700_000_000_000_000 + 9_876_540_000
        );
    }

    #[test]
    fn a_process_that_ended_and_was_not_collected_is_left_out() {
        let rest = "1 1 1 0 -1 0 0 0 0 0 5 7 0 0 20 0 1 0 99 0 0";
        assert!(parse_pid_stat(&format!("12 (a) S {rest}")).is_some());
        assert!(parse_pid_stat(&format!("12 (a) Z {rest}")).is_none());
        assert!(parse_pid_stat(&format!("12 (Z) S {rest}")).is_some());
    }

    #[test]
    fn pid_stat_that_is_cut_short_is_refused() {
        assert!(parse_pid_stat("12 (a) S 1 2").is_none());
        assert!(parse_pid_stat("garbage").is_none());
    }

    #[test]
    fn cpu_memory_and_boot_time() {
        let stat = "cpu  100 10 50 800 20 5 5 10 0 0\ncpu0 1 1 1 1 1 1 1 1 0 0\nbtime 1700000000\n";
        assert_eq!(parse_cpu(stat), Some((180, 1000)));
        assert_eq!(parse_boot_time(stat), Some(1_700_000_000));
        let mem = "MemTotal:       16000000 kB\nMemFree: 1 kB\nMemAvailable:   4000000 kB\n";
        assert_eq!(parse_meminfo(mem), Some((16_384_000_000, 12_288_000_000)));
        assert!(parse_meminfo("MemTotal: 1 kB\n").is_none());
    }

    #[test]
    fn only_whole_disks_are_counted() {
        for disk in ["sda", "nvme0n1", "vdb", "xvda", "mmcblk0", "hda"] {
            assert!(is_whole_disk(disk), "{disk}");
        }
        for not in [
            "sda1",
            "nvme0n1p2",
            "mmcblk0p1",
            "loop0",
            "dm-0",
            "md127",
            "ram0",
            "sr0",
            "vda12",
            "zram0",
        ] {
            assert!(!is_whole_disk(not), "{not}");
        }
        let text = "   8  0 sda 100 0 2000 50 200 0 4000 80 0 0 0\n\
                       8  1 sda1 90 0 1800 40 190 0 3900 70 0 0 0\n\
                     259  0 nvme0n1 10 0 100 5 20 0 300 8 0 0 0\n\
                       7  0 loop0 5 0 999 1 0 0 0 0 0 0 0\n\
                     253  0 dm-0 5 0 999 1 5 0 999 0 0 0 0\n";
        assert_eq!(parse_diskstats(text), (2000 + 4000 + 100 + 300) * 512);
    }

    #[test]
    fn network_counts_both_directions_without_loopback() {
        let text = "Inter-|   Receive                                                |  Transmit\n \
                    face |bytes    packets errs drop fifo frame compressed multicast|bytes    packets errs drop fifo colls carrier compressed\n    \
                    lo: 1000 10 0 0 0 0 0 0 1000 10 0 0 0 0 0 0\n  \
                    eth0: 5000 50 0 0 0 0 0 0 700 7 0 0 0 0 0 0\n  \
                    wlan0: 300 3 0 0 0 0 0 0 100 1 0 0 0 0 0 0\n";
        assert_eq!(parse_net_dev(text), 6100);
    }

    fn diag_message(inode: u32, acked: u64, received: u64) -> Vec<u8> {
        let mut body = vec![0u8; 72];
        body[68..72].copy_from_slice(&inode.to_ne_bytes());
        let mut info = vec![0u8; 232];
        info[120..128].copy_from_slice(&acked.to_ne_bytes());
        info[128..136].copy_from_slice(&received.to_ne_bytes());
        body.extend_from_slice(&((4 + info.len()) as u16).to_ne_bytes());
        body.extend_from_slice(&2u16.to_ne_bytes());
        body.extend_from_slice(&info);
        let mut m = ((16 + body.len()) as u32).to_ne_bytes().to_vec();
        m.extend_from_slice(&20u16.to_ne_bytes());
        m.extend_from_slice(&[0; 10]);
        m.extend_from_slice(&body);
        m
    }

    #[test]
    fn socket_dump_gives_bytes_per_socket_inode() {
        let mut buf = diag_message(111, 1000, 250);
        buf.extend(diag_message(0, 5, 5)); // a socket without an inode is not anyone's
        buf.extend(diag_message(222, 7, 3));
        let mut done = 20u32.to_ne_bytes().to_vec();
        done.extend_from_slice(&3u16.to_ne_bytes());
        done.extend_from_slice(&[0; 14]);
        buf.extend(done);
        let mut out = Vec::new();
        assert!(parse_sock_diag(&buf, &mut out));
        assert_eq!(out, vec![(111, 1250), (222, 10)]);
        assert_eq!(sock_diag_request(2, 1).len(), 72);
    }

    #[test]
    fn a_truncated_socket_dump_is_reported_as_unfinished() {
        let buf = diag_message(1, 1, 1);
        let mut out = Vec::new();
        assert!(!parse_sock_diag(&buf[..buf.len() - 10], &mut out));
        assert!(!parse_sock_diag(&buf, &mut out)); // no DONE message
    }

    #[test]
    fn process_io_statm_and_socket_links() {
        let io = "rchar: 1\nwchar: 2\nsyscr: 3\nsyscw: 4\nread_bytes: 4096\nwrite_bytes: 8192\ncancelled_write_bytes: 0\n";
        assert_eq!(parse_pid_io(io), Some((4096, 8192)));
        assert!(parse_pid_io("rchar: 1\n").is_none());
        assert_eq!(
            parse_statm_private("5000 300 100 10 0 50 0", 4096),
            Some(200 * 4096)
        );
        assert_eq!(socket_inode("socket:[12345]"), Some(12345));
        assert_eq!(socket_inode("/dev/null"), None);
        assert_eq!(socket_inode("anon_inode:[eventpoll]"), None);
    }
}
