//! What still runs on this computer for the agents: processes found by their mark or their
//! folder, with the TCP ports they listen on. Of a process only the program's name, its folder
//! and numbers leave this module: never its command line or a variable's value.

use crate::copies::{environment_of, folder_of};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::path::{Path, PathBuf};
use switchyard_proto::sweep::{own_processes, signal_if_same, MARKER};
use switchyard_proto::{Port, RunningBy};

/// A process that was started for an agent, or stands in an agent's folder.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Found {
    pub pid: u32,
    /// The start as the system counts it: with the pid it names this process and no other.
    pub start: u64,
    pub name: String,
    /// The names from the first of the same agent down to this one; empty when it is alone.
    pub chain: Vec<String>,
    pub ports: Vec<Port>,
    pub folder: Option<String>,
    pub since: Option<DateTime<Utc>>,
    pub memory_bytes: Option<u64>,
    pub session_id: String,
    pub by: RunningBy,
    /// The processes below it, which stay when it is stopped.
    pub below: u32,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StopError {
    /// No process with this pid and start time.
    Gone,
    /// The system's words.
    Refused(String),
}

/// Ends exactly this process: TERM, or KILL with `force`. One of another user is refused in the
/// system's words; pid 1 is never signalled.
pub fn stop(pid: u32, start: u64, force: bool) -> Result<(), StopError> {
    let signal = if force { libc::SIGKILL } else { libc::SIGTERM };
    if pid == 0 || pid == std::process::id() {
        return Err(StopError::Gone);
    }
    let same = (pid > 1).then(|| signal_if_same(pid, start, signal));
    match same.flatten() {
        None => Err(foreign(pid).map_or(StopError::Gone, StopError::Refused)),
        Some(result) => result.map_err(|e| StopError::Refused(e.to_string())),
    }
}

/// The system's words, when the pid is a process that this user may not signal.
fn foreign(pid: u32) -> Option<String> {
    let pid = i32::try_from(pid).ok()?;
    // SAFETY: signal 0 only asks; nothing is sent.
    if unsafe { libc::kill(pid, 0) } == 0 {
        return None;
    }
    let why = std::io::Error::last_os_error();
    (why.raw_os_error() == Some(libc::EPERM)).then(|| format!("It belongs to another user. {why}"))
}

/// A folder that says whose a process is. The computer's root and the home folder hold too much
/// for that.
fn telling(folder: &Path) -> Option<PathBuf> {
    let folder = std::fs::canonicalize(folder).ok()?;
    let home = std::env::var_os("HOME").and_then(|h| std::fs::canonicalize(h).ok());
    (folder.parent().is_some() && Some(&folder) != home.as_ref()).then_some(folder)
}

/// The processes of this user that carry an agent's mark, and those without one that stand in
/// one of `folders` (session id and its folder). This process and what started it are left out.
pub fn running(folders: &[(String, PathBuf)]) -> Vec<Found> {
    let folders: Vec<(&str, PathBuf)> = folders
        .iter()
        .filter_map(|(session, folder)| Some((session.as_str(), telling(folder)?)))
        .collect();
    let all: HashMap<u32, (u32, u64)> = own_processes()
        .into_iter()
        .map(|(pid, parent, start)| (pid, (parent, start)))
        .collect();
    let mut skip = HashSet::new();
    let mut at = std::process::id();
    while at > 1 && skip.insert(at) {
        at = all.get(&at).map_or(0, |(parent, _)| *parent);
    }

    let mut buffer = vec![0u8; 1024 * 1024];
    let mut owners: HashMap<u32, (String, RunningBy, Option<PathBuf>)> = HashMap::new();
    for &pid in all.keys().filter(|pid| !skip.contains(pid)) {
        let Ok(raw) = i32::try_from(pid) else {
            continue;
        };
        let mark = environment_of(raw, &mut buffer)
            .split(|b| *b == 0)
            .filter_map(|entry| {
                entry
                    .strip_prefix(MARKER.as_bytes())?
                    .strip_prefix(b"=")
                    .map(|id| String::from_utf8_lossy(id).into_owned())
            })
            .find(|id| switchyard_proto::sweep::is_valid_session_id(id));
        let folder = folder_of(raw);
        if let Some(session) = mark {
            owners.insert(pid, (session, RunningBy::Mark, folder));
            continue;
        }
        let Some(cwd) = &folder else { continue };
        // The innermost folder, when one agent's folder is inside another's.
        let inside = folders
            .iter()
            .filter(|(_, root)| cwd.starts_with(root))
            .max_by_key(|(_, root)| root.as_os_str().len());
        if let Some((session, _)) = inside {
            owners.insert(pid, (session.to_string(), RunningBy::Folder, folder));
        }
    }

    let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
    for (&pid, &(parent, _)) in &all {
        children.entry(parent).or_default().push(pid);
    }
    let below = |pid: u32| {
        let mut seen = HashSet::from([pid]);
        let mut next = vec![pid];
        while let Some(pid) = next.pop() {
            for &child in children.get(&pid).into_iter().flatten() {
                if seen.insert(child) {
                    next.push(child);
                }
            }
        }
        seen.len() as u32 - 1
    };

    let mut found: Vec<Found> = owners
        .iter()
        .map(|(&pid, (session, by, folder))| {
            let (mut parent, start) = all[&pid];
            let name = sys::name(pid);
            let mut chain = vec![name.clone()];
            while chain.len() < 5 && owners.get(&parent).is_some_and(|o| o.0 == *session) {
                chain.push(sys::name(parent));
                parent = all.get(&parent).map_or(0, |(up, _)| *up);
            }
            chain.reverse();
            if chain.len() == 1 {
                chain.clear();
            }
            Found {
                pid,
                start,
                name,
                chain,
                ports: listeners(pid),
                folder: folder.as_ref().map(|f| f.to_string_lossy().into_owned()),
                since: sys::since(start),
                memory_bytes: sys::memory(pid),
                session_id: session.clone(),
                by: *by,
                below: below(pid),
            }
        })
        .collect();
    found.sort_by_key(|f| (f.session_id.clone(), f.pid));
    found
}

fn port(address: IpAddr, port: u16) -> Port {
    let local = match address {
        IpAddr::V6(v6) => v6
            .to_ipv4_mapped()
            .map_or(v6.is_loopback(), |v4| v4.is_loopback()),
        IpAddr::V4(v4) => v4.is_loopback(),
    };
    Port {
        port,
        address: address.to_string(),
        open_to_network: !local,
    }
}

/// The TCP sockets on which this process listens; empty when the system does not tell.
pub fn listeners(pid: u32) -> Vec<Port> {
    let mut ports = sys::listeners(pid);
    ports.sort_by(|a, b| (a.port, &a.address).cmp(&(b.port, &b.address)));
    ports.dedup();
    ports
}

/// The listening sockets of `/proc/net/tcp` and `tcp6`: inode, address and port.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn listening(table: &str) -> Vec<(u64, IpAddr, u16)> {
    table
        .lines()
        .skip(1)
        .filter_map(|line| {
            let fields: Vec<&str> = line.split_whitespace().collect();
            // 0A is LISTEN.
            if fields.get(3) != Some(&"0A") {
                return None;
            }
            let (address, port) = fields.get(1)?.split_once(':')?;
            // Each group of eight digits is one word of the address, in the computer's order.
            let bytes: Vec<u8> = (0..address.len() / 8)
                .map(|i| u32::from_str_radix(address.get(i * 8..i * 8 + 8)?, 16).ok())
                .collect::<Option<Vec<u32>>>()?
                .into_iter()
                .flat_map(u32::to_ne_bytes)
                .collect();
            let address = match bytes.len() {
                4 => IpAddr::V4(Ipv4Addr::from(<[u8; 4]>::try_from(bytes).ok()?)),
                16 => IpAddr::V6(Ipv6Addr::from(<[u8; 16]>::try_from(bytes).ok()?)),
                _ => return None,
            };
            Some((
                fields.get(9)?.parse().ok()?,
                address,
                u16::from_str_radix(port, 16).ok()?,
            ))
        })
        .collect()
}

#[cfg(target_os = "linux")]
mod sys {
    use super::*;
    use std::fs;

    pub fn name(pid: u32) -> String {
        // The program's file, not `comm`: a program may write its command line into that.
        fs::read_link(format!("/proc/{pid}/exe"))
            .ok()
            .and_then(|exe| Some(exe.file_name()?.to_string_lossy().into_owned()))
            .map(|name| name.trim_end_matches(" (deleted)").to_string())
            .unwrap_or_else(|| "a program".into())
    }

    pub fn since(start: u64) -> Option<DateTime<Utc>> {
        let stat = fs::read_to_string("/proc/stat").ok()?;
        let boot: u64 = stat
            .lines()
            .find_map(|l| l.strip_prefix("btime "))?
            .trim()
            .parse()
            .ok()?;
        // SAFETY: sysconf has no preconditions.
        let ticks = u64::try_from(unsafe { libc::sysconf(libc::_SC_CLK_TCK) }).ok()?;
        DateTime::from_timestamp((boot + start / ticks.max(1)) as i64, 0)
    }

    pub fn memory(pid: u32) -> Option<u64> {
        let statm = fs::read_to_string(format!("/proc/{pid}/statm")).ok()?;
        let pages: u64 = statm.split_whitespace().nth(1)?.parse().ok()?;
        // SAFETY: sysconf has no preconditions.
        let page = u64::try_from(unsafe { libc::sysconf(libc::_SC_PAGESIZE) }).ok()?;
        Some(pages * page)
    }

    pub fn listeners(pid: u32) -> Vec<Port> {
        let sockets: HashSet<u64> = fs::read_dir(format!("/proc/{pid}/fd"))
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|fd| {
                let to = fs::read_link(fd.path()).ok()?;
                let inode = to.to_str()?.strip_prefix("socket:[")?.strip_suffix(']')?;
                inode.parse().ok()
            })
            .collect();
        if sockets.is_empty() {
            return Vec::new();
        }
        ["tcp", "tcp6"]
            .iter()
            .filter_map(|table| fs::read_to_string(format!("/proc/{pid}/net/{table}")).ok())
            .flat_map(|table| listening(&table))
            .filter(|(inode, ..)| sockets.contains(inode))
            .map(|(_, address, number)| port(address, number))
            .collect()
    }
}

#[cfg(target_os = "macos")]
mod sys {
    use super::*;

    const LIST_FDS: libc::c_int = 1;
    const SOCKET_INFO: libc::c_int = 3;
    const IS_SOCKET: u32 = 2;
    // `struct socket_fdinfo` of <sys/proc_info.h>, which the libc crate does not have. The same
    // on both processors.
    const SIZE: usize = 792;
    const KIND: usize = 256;
    const KIND_TCP: i32 = 2;
    const STATE: usize = 344;
    const STATE_LISTEN: i32 = 1;
    const LOCAL_PORT: usize = 268;
    const VERSIONS: usize = 288;
    const VERSION_6: u8 = 2;
    const LOCAL_6: usize = 312;
    const LOCAL_4: usize = 324;

    pub fn name(pid: u32) -> String {
        let mut path = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
        // SAFETY: the buffer is as long as said.
        let got =
            unsafe { libc::proc_pidpath(pid as i32, path.as_mut_ptr().cast(), path.len() as u32) };
        path.truncate(got.max(0) as usize);
        let path = String::from_utf8_lossy(&path);
        match path.rsplit('/').next() {
            Some(name) if !name.is_empty() => name.to_string(),
            _ => "a program".into(),
        }
    }

    pub fn since(start: u64) -> Option<DateTime<Utc>> {
        DateTime::from_timestamp((start / 1_000_000) as i64, 0)
    }

    pub fn memory(pid: u32) -> Option<u64> {
        // SAFETY: plain data, filled by the system as far as `size`.
        let mut info: libc::proc_taskinfo = unsafe { std::mem::zeroed() };
        let size = std::mem::size_of::<libc::proc_taskinfo>() as libc::c_int;
        let got = unsafe {
            libc::proc_pidinfo(
                pid as i32,
                libc::PROC_PIDTASKINFO,
                0,
                (&mut info as *mut libc::proc_taskinfo).cast(),
                size,
            )
        };
        (got == size).then_some(info.pti_resident_size)
    }

    fn descriptors(pid: u32) -> Vec<libc::proc_fdinfo> {
        let pid = pid as i32;
        let each = std::mem::size_of::<libc::proc_fdinfo>();
        // SAFETY: a null buffer asks for the size only.
        let size = unsafe { libc::proc_pidinfo(pid, LIST_FDS, 0, std::ptr::null_mut(), 0) };
        if size <= 0 {
            return Vec::new();
        }
        let room = size as usize / each + 16;
        let mut all: Vec<libc::proc_fdinfo> = (0..room)
            .map(|_| libc::proc_fdinfo {
                proc_fd: 0,
                proc_fdtype: 0,
            })
            .collect();
        // SAFETY: the buffer is `room * each` bytes long.
        let got = unsafe {
            libc::proc_pidinfo(
                pid,
                LIST_FDS,
                0,
                all.as_mut_ptr().cast(),
                (room * each) as i32,
            )
        };
        all.truncate(got.max(0) as usize / each);
        all
    }

    pub fn listeners(pid: u32) -> Vec<Port> {
        descriptors(pid)
            .iter()
            .filter(|d| d.proc_fdtype == IS_SOCKET)
            .filter_map(|d| {
                let mut info = [0u8; SIZE];
                // SAFETY: the buffer is `SIZE` bytes, the size of the structure.
                let got = unsafe {
                    libc::proc_pidfdinfo(
                        pid as i32,
                        d.proc_fd,
                        SOCKET_INFO,
                        info.as_mut_ptr().cast(),
                        SIZE as i32,
                    )
                };
                let int = |at: usize| {
                    i32::from_ne_bytes([info[at], info[at + 1], info[at + 2], info[at + 3]])
                };
                if got != SIZE as i32 || int(KIND) != KIND_TCP || int(STATE) != STATE_LISTEN {
                    return None;
                }
                // The port is kept as it goes over the network.
                let number = u16::from_be(int(LOCAL_PORT) as u16);
                let address = match info[VERSIONS] & VERSION_6 != 0 {
                    true => IpAddr::V6(Ipv6Addr::from(
                        <[u8; 16]>::try_from(&info[LOCAL_6..LOCAL_6 + 16]).ok()?,
                    )),
                    false => IpAddr::V4(Ipv4Addr::from(
                        <[u8; 4]>::try_from(&info[LOCAL_4..LOCAL_4 + 4]).ok()?,
                    )),
                };
                Some(port(address, number))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_listening_sockets_of_the_kernel_table_are_read() {
        // As a little-endian computer writes it; the address is read in the computer's order.
        let local = u32::from_ne_bytes([127, 0, 0, 1]);
        let table = format!(
            "  sl  local_address rem_address   st tx rx tr tm retrnsmt   uid  timeout inode\n\
             \x20  0: {local:08X}:1F90 00000000:0000 0A 0:0 00:0 0  1000 0 4242 1\n\
             \x20  1: {local:08X}:1F91 {local:08X}:0050 01 0:0 00:0 0  1000 0 4243 1\n"
        );
        assert_eq!(
            listening(&table),
            [(4242, IpAddr::V4(Ipv4Addr::LOCALHOST), 8080)]
        );
    }
}
