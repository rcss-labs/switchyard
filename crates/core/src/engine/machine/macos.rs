//! macOS: libc's mach, libproc and sysctl calls, IOKit for the disks, and `nettop` for the
//! traffic of each process (the only way that works without root).

use super::nettop::parse_nettop;
use super::probe::{NetCounter, Probe, ProcInfo, ProcUsage, Totals};
use std::collections::HashMap;
use std::ffi::{c_char, c_void};
use std::io::Read;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const NETTOP: &str = "/usr/bin/nettop";
const NETTOP_EVERY: Duration = Duration::from_secs(10);
const NETTOP_TIMEOUT: Duration = Duration::from_secs(20);
/// A reading older than this is not used: the figure is then not available.
const NETTOP_STALE: Duration = Duration::from_secs(45);

// libc marks these two as deprecated in favour of a whole extra crate; they live in libSystem.
extern "C" {
    fn mach_timebase_info(info: *mut [u32; 2]) -> i32;
    fn mach_host_self() -> u32;
}

type Reading = (Instant, HashMap<u32, u64>);

/// Runs `nettop` in a thread of its own, one run at a time, each killed after a timeout, and
/// keeps the latest answer. The probe asks it for numbers without ever waiting.
struct NettopFeed {
    latest: Arc<Mutex<Option<Reading>>>,
    stop: Arc<AtomicBool>,
}

/// Kills the child when it goes out of scope, whatever the reason.
struct KillOnDrop(std::process::Child);
impl Drop for KillOnDrop {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn run_nettop(stop: &AtomicBool) -> Option<String> {
    let child = std::process::Command::new(NETTOP)
        .args(["-P", "-x", "-L", "1", "-J", "bytes_in,bytes_out"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()?;
    let mut child = KillOnDrop(child);
    let mut out = child.0.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut text = String::new();
        out.read_to_string(&mut text).ok().map(|_| text)
    });
    let deadline = Instant::now() + NETTOP_TIMEOUT;
    loop {
        match child.0.try_wait() {
            Ok(Some(status)) => {
                let text = reader.join().ok().flatten();
                return status.success().then_some(text).flatten();
            }
            Ok(None) if Instant::now() < deadline && !stop.load(Ordering::Relaxed) => {
                std::thread::sleep(Duration::from_millis(100));
            }
            _ => return None, // the guard kills it; the reader ends with the pipe
        }
    }
}

impl NettopFeed {
    fn start() -> Self {
        let latest = Arc::new(Mutex::new(None));
        let stop = Arc::new(AtomicBool::new(false));
        let (l, s) = (latest.clone(), stop.clone());
        let _ = std::thread::Builder::new()
            .name("machine-nettop".into())
            .spawn(move || {
                while !s.load(Ordering::Relaxed) {
                    let started = Instant::now();
                    if let Some(text) = run_nettop(&s) {
                        *l.lock().unwrap() = Some((Instant::now(), parse_nettop(&text)));
                    }
                    while !s.load(Ordering::Relaxed) && started.elapsed() < NETTOP_EVERY {
                        std::thread::sleep(Duration::from_millis(100));
                    }
                }
            });
        Self { latest, stop }
    }
}

impl Drop for NettopFeed {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

pub struct MacProbe {
    timebase: (u64, u64),
    page_size: u64,
    nettop: Option<NettopFeed>,
}

impl MacProbe {
    pub fn new() -> Self {
        let mut tb = [1u32, 1u32];
        // SAFETY: `tb` is a valid out-parameter (numerator, denominator).
        unsafe { mach_timebase_info(&mut tb) };
        // SAFETY: sysconf has no preconditions.
        let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
        Self {
            timebase: (u64::from(tb[0].max(1)), u64::from(tb[1].max(1))),
            page_size: page.max(4096) as u64,
            nettop: None,
        }
    }

    fn cpu_ticks(&self) -> Option<(u64, u64)> {
        let mut info: libc::host_cpu_load_info = unsafe { std::mem::zeroed() };
        let mut count = libc::HOST_CPU_LOAD_INFO_COUNT;
        // SAFETY: `info` is big enough for `count` integers.
        let rc = unsafe {
            libc::host_statistics64(
                mach_host_self(),
                libc::HOST_CPU_LOAD_INFO,
                &mut info as *mut _ as *mut i32,
                &mut count,
            )
        };
        if rc != 0 {
            return None;
        }
        let t = info.cpu_ticks.map(u64::from);
        let idle = t[libc::CPU_STATE_IDLE as usize];
        let total: u64 = t.iter().sum();
        Some((total - idle, total))
    }

    /// Used the way Activity Monitor counts it: app memory, wired and compressed.
    fn memory_used(&self) -> Option<u64> {
        let mut vm: libc::vm_statistics64 = unsafe { std::mem::zeroed() };
        let mut count = libc::HOST_VM_INFO64_COUNT;
        // SAFETY: `vm` is big enough for `count` integers.
        let rc = unsafe {
            libc::host_statistics64(
                mach_host_self(),
                libc::HOST_VM_INFO64,
                &mut vm as *mut _ as *mut i32,
                &mut count,
            )
        };
        if rc != 0 {
            return None;
        }
        let pages = u64::from(vm.internal_page_count).saturating_sub(u64::from(vm.purgeable_count))
            + u64::from(vm.wire_count)
            + u64::from(vm.compressor_page_count);
        Some(pages * self.page_size)
    }
}

impl Probe for MacProbe {
    fn totals(&mut self) -> Totals {
        let (busy, total) = self.cpu_ticks().unwrap_or((0, 0));
        Totals {
            cores: super::system_cores(),
            cpu_busy_ticks: busy,
            cpu_total_ticks: total,
            memory_used: self.memory_used().unwrap_or(0),
            memory_total: super::system_memory(),
            disk_bytes: iokit::disk_bytes(),
            network_bytes: interface_bytes(),
        }
    }

    fn processes(&mut self) -> Vec<ProcInfo> {
        // SAFETY: a null buffer asks for the size only.
        let size = unsafe { libc::proc_listpids(1, 0, std::ptr::null_mut(), 0) };
        if size <= 0 {
            return Vec::new();
        }
        let mut pids = vec![0i32; size as usize / 4 + 64];
        // SAFETY: the buffer is `pids.len() * 4` bytes long.
        let got =
            unsafe { libc::proc_listpids(1, 0, pids.as_mut_ptr().cast(), (pids.len() * 4) as i32) };
        pids.truncate(got.max(0) as usize / 4);
        pids.into_iter()
            .filter(|p| *p > 0)
            .filter_map(process_info)
            .collect()
    }

    fn tree(&mut self, roots: &[u32]) -> Vec<ProcInfo> {
        let mut out = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let mut stack: Vec<i32> = roots.iter().map(|p| *p as i32).collect();
        while let Some(pid) = stack.pop() {
            if !seen.insert(pid) {
                continue;
            }
            let Some(info) = process_info(pid) else {
                continue;
            };
            out.push(info);
            let mut kids = [0i32; 1024];
            // SAFETY: the buffer is 4096 bytes; the answer is the number of pids written.
            let found = unsafe {
                libc::proc_listchildpids(
                    pid,
                    kids.as_mut_ptr().cast(),
                    std::mem::size_of_val(&kids) as i32,
                )
            };
            let n = (found.max(0) as usize).min(kids.len());
            stack.extend(kids[..n].iter().filter(|k| **k > 0));
        }
        out
    }

    fn usage(&mut self, pids: &[u32]) -> HashMap<u32, ProcUsage> {
        if pids.is_empty() {
            // nobody to ask about: nettop is not run for nothing (dropping it stops it)
            self.nettop = None;
            return HashMap::new();
        }
        let feed = self.nettop.get_or_insert_with(NettopFeed::start);
        let net = feed.latest.lock().unwrap().clone();
        let mut out = HashMap::new();
        for &pid in pids {
            let mut ru: libc::rusage_info_v4 = unsafe { std::mem::zeroed() };
            // SAFETY: the buffer is a `rusage_info_v4`, the flavor that asks for it.
            let rc = unsafe {
                libc::proc_pid_rusage(
                    pid as i32,
                    libc::RUSAGE_INFO_V4,
                    (&mut ru as *mut libc::rusage_info_v4).cast(),
                )
            };
            let network = match &net {
                Some((at, per_pid)) if at.elapsed() <= NETTOP_STALE => Some(NetCounter {
                    bytes: per_pid.get(&pid).copied().unwrap_or(0),
                    at: *at,
                }),
                _ => None,
            };
            if rc != 0 {
                // gone, or not ours to look at: the counters are not available
                if process_alive(pid) {
                    out.insert(pid, ProcUsage::default());
                }
                continue;
            }
            let (num, den) = self.timebase;
            let to_nanos = |t: u64| (u128::from(t) * u128::from(num) / u128::from(den)) as u64;
            out.insert(
                pid,
                ProcUsage {
                    // in the same mach time units as the process's own time
                    child_cpu_nanos: Some(to_nanos(
                        ru.ri_child_user_time
                            .saturating_add(ru.ri_child_system_time),
                    )),
                    cpu_nanos: Some(to_nanos(ru.ri_user_time.saturating_add(ru.ri_system_time))),
                    memory_bytes: Some(ru.ri_phys_footprint),
                    disk_bytes: Some(
                        ru.ri_diskio_bytesread
                            .saturating_add(ru.ri_diskio_byteswritten),
                    ),
                    disk_written_bytes: Some(ru.ri_diskio_byteswritten),
                    network,
                },
            );
        }
        out
    }
}

pub(super) fn process_info(pid: i32) -> Option<ProcInfo> {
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
    // 5 is SZOMB: ended and waiting to be collected, its counters are gone
    if got != want || info.pbi_status == 5 {
        return None;
    }
    let name = c_name(&info.pbi_name)
        .filter(|n| !n.is_empty())
        .or_else(|| c_name(&info.pbi_comm))
        .unwrap_or_default();
    Some(ProcInfo {
        pid: pid as u32,
        ppid: info.pbi_ppid,
        start_unix_micros: info.pbi_start_tvsec * 1_000_000 + info.pbi_start_tvusec,
        name,
    })
}

fn process_alive(pid: u32) -> bool {
    // SAFETY: signal 0 only checks that the process exists.
    let rc = unsafe { libc::kill(pid as i32, 0) };
    rc == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

fn c_name(raw: &[c_char]) -> Option<String> {
    let bytes: Vec<u8> = raw
        .iter()
        .take_while(|c| **c != 0)
        .map(|c| *c as u8)
        .collect();
    String::from_utf8(bytes).ok()
}

/// Bytes in plus out of the Ethernet-type interfaces (Wi-Fi, cables, adapters). Loopback, VPN
/// tunnels and bridges are left out so that nothing is counted twice. The routing socket lists
/// the interfaces, but its counters are cut to 32 bits; the full 64-bit ones come from the
/// `ifmib` sysctl, one call per interface.
fn interface_bytes() -> Option<u64> {
    const RTM_IFINFO2: u8 = 0x12;
    const IFT_ETHER: u8 = 6;
    let mut mib = [libc::CTL_NET, libc::PF_ROUTE, 0, 0, libc::NET_RT_IFLIST2, 0];
    let list = sysctl_bytes(&mut mib, 0)?;
    let mut indexes = Vec::new();
    let mut at = 0usize;
    // if_msghdr2: ifm_index at 12, the if_data64 behind a header of 32 bytes (its type first)
    while at + 36 <= list.len() {
        let msg_len = u16::from_ne_bytes([list[at], list[at + 1]]) as usize;
        if msg_len == 0 {
            break;
        }
        if list[at + 3] == RTM_IFINFO2 && list[at + 32] == IFT_ETHER {
            indexes.push(i32::from(u16::from_ne_bytes([
                list[at + 12],
                list[at + 13],
            ])));
        }
        at += msg_len;
    }
    let mut total = 0u64;
    for index in indexes {
        // CTL_NET, PF_LINK, NETLINK_GENERIC, IFMIB_IFDATA, interface, IFDATA_GENERAL
        let mut mib = [libc::CTL_NET, libc::PF_LINK, 0, 2, index, 1];
        // ifmibdata: 52 bytes of names and flags, then if_data64 (ibytes at 64, obytes at 72)
        let Some(d) = sysctl_bytes(&mut mib, 1024).filter(|d| d.len() >= 52 + 80) else {
            continue;
        };
        let u = |o: usize| u64::from_ne_bytes(d[52 + o..52 + o + 8].try_into().unwrap());
        if d[52] == IFT_ETHER {
            total = total.saturating_add(u(64)).saturating_add(u(72));
        }
    }
    Some(total)
}

/// Reads a sysctl into a buffer; `extra` bytes of room are added to the size the system gives.
fn sysctl_bytes(mib: &mut [libc::c_int; 6], extra: usize) -> Option<Vec<u8>> {
    let mut len = 0usize;
    // SAFETY: a null buffer asks for the size.
    let rc = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            6,
            std::ptr::null_mut(),
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    };
    if rc != 0 {
        return None;
    }
    let mut buf = vec![0u8; len + extra.max(4096)];
    len = buf.len();
    // SAFETY: `buf` is `len` bytes.
    let rc = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            6,
            buf.as_mut_ptr().cast(),
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    };
    if rc != 0 {
        return None;
    }
    buf.truncate(len);
    Some(buf)
}

mod iokit {
    use std::ffi::{c_char, c_void};

    #[link(name = "IOKit", kind = "framework")]
    extern "C" {
        fn IOServiceMatching(name: *const c_char) -> *mut c_void;
        fn IOServiceGetMatchingServices(port: u32, matching: *mut c_void, it: *mut u32) -> i32;
        fn IOIteratorNext(it: u32) -> u32;
        fn IOObjectRelease(o: u32) -> i32;
        fn IORegistryEntryCreateCFProperties(
            entry: u32,
            props: *mut *mut c_void,
            allocator: *const c_void,
            options: u32,
        ) -> i32;
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        fn CFDictionaryGetValue(d: *const c_void, key: *const c_void) -> *const c_void;
        fn CFStringCreateWithCString(
            alloc: *const c_void,
            s: *const c_char,
            encoding: u32,
        ) -> *const c_void;
        fn CFNumberGetValue(n: *const c_void, kind: i64, out: *mut c_void) -> u8;
        fn CFRelease(o: *const c_void);
    }

    const UTF8: u32 = 0x0800_0100;
    const SINT64: i64 = 4;

    unsafe fn cf_str(s: &std::ffi::CStr) -> *const c_void {
        CFStringCreateWithCString(std::ptr::null(), s.as_ptr(), UTF8)
    }

    unsafe fn number(dict: *const c_void, key: &std::ffi::CStr) -> Option<u64> {
        let k = cf_str(key);
        let v = CFDictionaryGetValue(dict, k);
        CFRelease(k);
        if v.is_null() {
            return None;
        }
        let mut out: i64 = 0;
        (CFNumberGetValue(v, SINT64, (&mut out as *mut i64).cast()) != 0)
            .then_some(out.max(0) as u64)
    }

    /// Bytes read plus written by every block storage driver since boot.
    pub fn disk_bytes() -> Option<u64> {
        // SAFETY: plain IOKit/CoreFoundation calls; every object created here is released.
        unsafe {
            let matching = IOServiceMatching(c"IOBlockStorageDriver".as_ptr());
            if matching.is_null() {
                return None;
            }
            let mut it = 0u32;
            // the call consumes `matching`; port 0 is the default master port
            if IOServiceGetMatchingServices(0, matching, &mut it) != 0 {
                return None;
            }
            let mut total = 0u64;
            let mut any = false;
            loop {
                let entry = IOIteratorNext(it);
                if entry == 0 {
                    break;
                }
                let mut props: *mut c_void = std::ptr::null_mut();
                if IORegistryEntryCreateCFProperties(entry, &mut props, std::ptr::null(), 0) == 0
                    && !props.is_null()
                {
                    let key = cf_str(c"Statistics");
                    let stats = CFDictionaryGetValue(props, key);
                    CFRelease(key);
                    if !stats.is_null() {
                        if let (Some(r), Some(w)) = (
                            number(stats, c"Bytes (Read)"),
                            number(stats, c"Bytes (Write)"),
                        ) {
                            total = total.saturating_add(r).saturating_add(w);
                            any = true;
                        }
                    }
                    CFRelease(props);
                }
                IOObjectRelease(entry);
            }
            IOObjectRelease(it);
            any.then_some(total)
        }
    }
}

#[cfg(test)]
mod tests {
    /// The counters are the whole system's, not cut to 32 bits: they agree with `netstat`.
    #[test]
    fn interface_bytes_agree_with_netstat() {
        let ours = super::interface_bytes().expect("interface counters");
        let out = std::process::Command::new("/usr/sbin/netstat")
            .arg("-ib")
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        // `Name Mtu Network Address Ipkts Ierrs Ibytes Opkts Oerrs Obytes Coll` of the link rows
        // that carry a hardware address (loopback, tunnels and bridges have other types, so
        // only count that this is not smaller than what netstat shows for the en* links)
        let theirs: u64 = text
            .lines()
            .filter(|l| l.starts_with("en") && l.contains("<Link#"))
            .filter_map(|l| {
                let f: Vec<&str> = l.split_whitespace().collect();
                Some(f.get(6)?.parse::<u64>().ok()? + f.get(9)?.parse::<u64>().ok()?)
            })
            .sum();
        assert!(ours + 50_000_000 >= theirs, "ours {ours} theirs {theirs}");
        assert!(
            ours.saturating_sub(theirs) < 1 << 30,
            "ours {ours} theirs {theirs}"
        );
    }

    #[test]
    fn the_tree_below_a_process_is_found_without_reading_the_whole_table() {
        use super::Probe;
        let mut shell = std::process::Command::new("sh")
            .args(["-c", "sleep 30 & sleep 30 & wait"])
            .spawn()
            .unwrap();
        let mut probe = super::MacProbe::new();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        let tree = loop {
            let tree = probe.tree(&[shell.id()]);
            // A child has the shell's name until it has become `sleep`.
            let sleeps = tree.iter().filter(|p| p.name == "sleep").count();
            if sleeps >= 2 || std::time::Instant::now() > deadline {
                break tree;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        };
        let _ = shell.kill();
        let _ = shell.wait();
        let sleeps = tree.iter().filter(|p| p.name == "sleep").count();
        assert_eq!(sleeps, 2, "{tree:?}");
        assert_eq!(tree.len(), 3);
        assert!(tree.iter().any(|p| p.pid == shell.id()));
    }

    #[test]
    fn nettop_runs_only_while_there_are_processes_to_ask_about() {
        use super::Probe;
        let mut probe = super::MacProbe::new();
        probe.usage(&[]);
        assert!(probe.nettop.is_none());
        probe.usage(&[std::process::id()]);
        assert!(probe.nettop.is_some());
        probe.usage(&[]);
        assert!(probe.nettop.is_none());
    }

    #[test]
    fn disk_counters_are_available() {
        assert!(super::iokit::disk_bytes().is_some_and(|b| b > 0));
    }
}
