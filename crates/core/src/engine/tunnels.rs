//! `tunnels.*`: a local port that reaches a port through a host, each held by one `ssh` of its
//! own. Every process is noted with its start time, so that it, and no other, can be ended, also
//! by the next Core after this one was killed.

use super::procs::ProcId;
use super::*;
use std::collections::VecDeque;
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::Path;
use std::process::Stdio;
use std::time::{Duration, Instant};
use switchyard_proto::{Tunnel, TunnelOpen, TunnelState, Tunnels, LOCAL_HOST};
use switchyard_runner::ssh::{tunnel_argv, SshOptions};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;

const MOST_OPEN: usize = 50;
const MOST_EARLIER: usize = 20;
const TRIES: u32 = 5;
/// How long `ssh` has to end after SIGTERM.
const END_WAIT: Duration = Duration::from_secs(2);
/// Between two looks at whether the port answers yet.
const LOOK: Duration = Duration::from_millis(100);
const NOTE: &str =
    "A tunnel listens on 127.0.0.1 only. Everything on this computer can use it, agents too.";

#[derive(Default)]
struct Inner {
    /// In the order they were opened.
    open: Vec<Entry>,
    /// What `earlier` is read from, the latest first. The open ones are in it too, so that they
    /// are still offered after a Core that was killed.
    remembered: Vec<Tunnel>,
    /// The `ssh` processes that run, as noted on disk.
    procs: Vec<ProcId>,
    stopping: bool,
}

struct Entry {
    tunnel: Tunnel,
    /// The owner chose the local port; it is never replaced by another.
    named: bool,
    stop: watch::Sender<bool>,
    task: Option<tokio::task::JoinHandle<()>>,
}

#[derive(Default)]
pub(crate) struct TunnelsState {
    inner: Mutex<Inner>,
    kept: PathBuf,
    noted: PathBuf,
    /// When `tunnels_changed` was last sent, and whether one waits to be.
    told: Mutex<(Option<Instant>, bool)>,
}

impl TunnelsState {
    pub(crate) fn load(data_dir: &Path) -> TunnelsState {
        let kept = data_dir.join("tunnels.json");
        let noted = data_dir.join("tunnel_procs.json");
        let inner = Inner {
            remembered: super::own_file::read(&kept),
            procs: super::own_file::read(&noted),
            ..Inner::default()
        };
        TunnelsState {
            inner: Mutex::new(inner),
            kept,
            noted,
            told: Mutex::default(),
        }
    }

    fn keep(&self, inner: &Inner) {
        write(&self.kept, &inner.remembered);
    }

    fn note(&self, inner: &Inner) {
        write(&self.noted, &inner.procs);
    }

    /// Puts a tunnel at the front of what is remembered, in place of one to the same target.
    fn remember(&self, inner: &mut Inner, tunnel: &Tunnel) {
        inner.remembered.retain(|t| !same_target(t, tunnel));
        let closed = Tunnel {
            state: TunnelState::Closed,
            since: None,
            tries: None,
            reason: None,
            also_forwards: Vec::new(),
            ..tunnel.clone()
        };
        inner.remembered.insert(0, closed);
        let open: Vec<String> = inner.open.iter().map(|e| e.tunnel.id.clone()).collect();
        let mut others = 0;
        inner.remembered.retain(|t| {
            open.contains(&t.id) || {
                others += 1;
                others <= MOST_EARLIER
            }
        });
        self.keep(inner);
    }

    fn view(&self) -> Tunnels {
        let inner = self.inner.lock().unwrap();
        let open: Vec<Tunnel> = inner.open.iter().map(|e| e.tunnel.clone()).collect();
        let earlier = inner
            .remembered
            .iter()
            .filter(|t| !open.iter().any(|o| same_target(o, t)))
            .take(MOST_EARLIER)
            .cloned()
            .collect();
        Tunnels {
            open,
            earlier,
            notes: vec![NOTE.into()],
        }
    }
}

fn write<T: Serialize>(file: &Path, what: &T) {
    let written = serde_json::to_vec(what)
        .map_err(std::io::Error::from)
        .and_then(|text| super::own_file::write(file, &text));
    if let Err(e) = written {
        tracing::warn!("{} is not written: {e}", file.display());
    }
}

fn same_target(a: &Tunnel, b: &Tunnel) -> bool {
    (&a.host, &a.target_host, a.target_port) == (&b.host, &b.target_host, b.target_port)
}

fn check_target_host(host: &str) -> Result<(), RpcError> {
    let ok = !host.is_empty()
        && host.len() <= 253
        && !host.starts_with('-')
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':' | '_'));
    match ok {
        true => Ok(()),
        false => Err(invalid(
            "The target is a host name or an address: letters, digits, '.', '-', ':' and '_'.",
        )),
    }
}

fn loopback(port: u16) -> SocketAddr {
    SocketAddr::from((Ipv4Addr::LOCALHOST, port))
}

fn answers(port: u16) -> bool {
    TcpStream::connect_timeout(&loopback(port), Duration::from_secs(1)).is_ok()
}

/// Nothing answers on it and it can be bound. A server that listens on every address leaves
/// 127.0.0.1 free to bind, and would be hidden by the tunnel.
fn is_free(port: u16) -> bool {
    !answers(port) && TcpListener::bind(loopback(port)).is_ok()
}

/// `want` when it is free, else the next free one. A port that only the system may use starts
/// at 8000 above it (443 becomes 8443).
fn pick(want: u16, avoid: &[u16]) -> Option<u16> {
    let refused = TcpListener::bind(loopback(want))
        .is_err_and(|e| e.kind() == std::io::ErrorKind::PermissionDenied);
    let start = match refused && want < 1024 {
        true => 8000 + want,
        false => want,
    };
    (start..=u16::MAX)
        .chain(1024..start)
        .find(|p| !avoid.contains(p) && is_free(*p))
}

/// The local ports of other tunnels, also of those where nothing listens yet.
fn held(inner: &Inner, but: &str) -> Vec<u16> {
    inner
        .open
        .iter()
        .filter(|e| e.tunnel.id != but && e.tunnel.state != TunnelState::Lost)
        .filter_map(|e| e.tunnel.local_port)
        .collect()
}

/// The ports of the `localforward` lines of `ssh -G`; a socket path is none.
fn local_forwards(config: &str) -> Vec<u16> {
    let mut ports = Vec::new();
    for line in config.lines() {
        let mut words = line.split_whitespace();
        if words.next() != Some("localforward") {
            continue;
        }
        let listen = words.next().filter(|w| !w.starts_with('/'));
        let port = listen.and_then(|w| w.rsplit(':').next()?.parse().ok());
        if let Some(port) = port.filter(|p| !ports.contains(p)) {
            ports.push(port);
        }
    }
    ports
}

/// What `ssh` said last. When it could not forward, its last line does not say why; an earlier
/// one does.
fn reason(said: &VecDeque<String>) -> Option<String> {
    let last = said.back()?;
    let why = (last == "Could not request local forwarding.")
        .then(|| said.iter().find(|l| l.starts_with("bind ")))
        .flatten();
    Some(why.unwrap_or(last).clone())
}

enum Ran {
    /// Core ended it.
    Stopped,
    Ended {
        reason: String,
        opened: bool,
    },
}

impl Engine {
    /// Ends the tunnels of a Core that did not end them itself. Only a process with the noted pid
    /// and the noted start time is signalled.
    pub(super) async fn tunnels_sweep(&self) {
        let stale = self.tunnels.inner.lock().unwrap().procs.clone();
        let ends: Vec<_> = stale
            .into_iter()
            .map(|p| tokio::spawn(async move { p.end(END_WAIT).await.then_some(p) }))
            .collect();
        for end in ends {
            if let Ok(Some(gone)) = end.await {
                self.tunnel_proc_gone(gone);
            }
        }
    }

    fn tunnel_proc_gone(&self, gone: ProcId) {
        let mut inner = self.tunnels.inner.lock().unwrap();
        inner.procs.retain(|p| *p != gone);
        self.tunnels.note(&inner);
    }

    /// Sends `tunnels_changed`, at most once a second.
    fn tunnels_changed(&self) {
        const EVERY: Duration = Duration::from_secs(1);
        let mut told = self.tunnels.told.lock().unwrap();
        if told.1 {
            return;
        }
        let wait = told
            .0
            .map_or(Duration::ZERO, |last| EVERY.saturating_sub(last.elapsed()));
        if wait.is_zero() {
            told.0 = Some(Instant::now());
            self.bus.publish(&Event::TunnelsChanged {});
            return;
        }
        told.1 = true;
        let engine = self.arc();
        tokio::spawn(async move {
            tokio::time::sleep(wait).await;
            let mut told = engine.tunnels.told.lock().unwrap();
            *told = (Some(Instant::now()), false);
            engine.bus.publish(&Event::TunnelsChanged {});
        });
    }

    pub(super) fn tunnels_list(&self) -> ApiResult {
        to_value(&self.tunnels.view())
    }

    pub(super) fn tunnels_open(&self, p: TunnelOpen) -> ApiResult {
        let target_host = p.target_host.unwrap_or_else(|| "127.0.0.1".into());
        check_target_host(&target_host)?;
        if p.target_port == 0 || p.local_port == Some(0) {
            return Err(invalid("A port is 1 to 65535."));
        }
        let host = (p.host != LOCAL_HOST)
            .then(|| self.store.get_host(&p.host).map_err(store_err))
            .transpose()?
            .flatten()
            .ok_or_else(|| not_found("host"))?;
        if !self.host_connected(&host.name) {
            return Err(rpc(
                error_code::CONNECTOR_UNREACHABLE,
                format!("{} is not connected.", host.name),
            ));
        }
        let mut tunnel = Tunnel {
            id: uuid::Uuid::new_v4().to_string(),
            name: p
                .name
                .map(|n| n.trim().to_string())
                .filter(|n| !n.is_empty()),
            host: host.name,
            target_host,
            target_port: p.target_port,
            local_port: None,
            state: TunnelState::Connecting,
            since: None,
            tries: None,
            reason: None,
            also_forwards: Vec::new(),
        };
        {
            let mut inner = self.tunnels.inner.lock().unwrap();
            if inner.stopping {
                return Err(conflict("Switchyard is stopping."));
            }
            // "Open again": the lost row of this target makes way.
            inner.open.retain(|e| {
                e.tunnel.state != TunnelState::Lost || !same_target(&e.tunnel, &tunnel)
            });
            if inner.open.len() >= MOST_OPEN {
                return Err(conflict("50 tunnels are open. Close one first."));
            }
            let held = held(&inner, &tunnel.id);
            tunnel.local_port = Some(match p.local_port {
                Some(port) if held.contains(&port) || !is_free(port) => {
                    return Err(RpcError {
                        data: Some(json!({ "port": port })),
                        ..conflict(format!("Port {port} on this computer is taken."))
                    })
                }
                Some(port) => port,
                None => pick(tunnel.target_port, &held)
                    .ok_or_else(|| conflict("No port on this computer is free."))?,
            });
            let (stop, stopped) = watch::channel(false);
            let task = tokio::spawn(supervise(
                self.arc(),
                tunnel.id.clone(),
                host.ssh_target,
                stopped,
            ));
            inner.open.push(Entry {
                tunnel: tunnel.clone(),
                named: p.local_port.is_some(),
                stop,
                task: Some(task),
            });
            self.tunnels.remember(&mut inner, &tunnel);
        }
        self.tunnels_changed();
        self.tunnels_list()
    }

    /// Ends the tunnel's process and waits until it is gone. False: there is no such tunnel.
    async fn tunnel_end(&self, id: &str) -> bool {
        let task = {
            let mut inner = self.tunnels.inner.lock().unwrap();
            let Some(entry) = inner.open.iter_mut().find(|e| e.tunnel.id == id) else {
                return false;
            };
            entry.stop.send_replace(true);
            entry.task.take()
        };
        if let Some(task) = task {
            let _ = task.await;
        }
        let mut inner = self.tunnels.inner.lock().unwrap();
        if let Some(at) = inner.open.iter().position(|e| e.tunnel.id == id) {
            let entry = inner.open.remove(at);
            self.tunnels.remember(&mut inner, &entry.tunnel);
        }
        drop(inner);
        self.tunnels_changed();
        true
    }

    pub(super) async fn tunnels_close(&self, id: &str) -> ApiResult {
        if !self.tunnel_end(id).await {
            return Err(not_found("tunnel"));
        }
        self.tunnels_list()
    }

    pub(super) fn tunnels_forget(&self, id: &str) -> ApiResult {
        {
            let mut inner = self.tunnels.inner.lock().unwrap();
            let open = inner.open.iter().any(|e| e.tunnel.id == id);
            let before = inner.remembered.len();
            inner.remembered.retain(|t| open || t.id != id);
            if inner.remembered.len() == before {
                return Err(not_found("tunnel"));
            }
            self.tunnels.keep(&inner);
        }
        self.tunnels_changed();
        self.tunnels_list()
    }

    pub(super) async fn tunnels_host_removed(&self, host: &str) {
        let ids: Vec<String> = {
            let inner = self.tunnels.inner.lock().unwrap();
            let of_host = inner.open.iter().filter(|e| e.tunnel.host == host);
            of_host.map(|e| e.tunnel.id.clone()).collect()
        };
        for id in ids {
            self.tunnel_end(&id).await;
        }
    }

    /// Core stops: every tunnel ends with it.
    pub(super) async fn tunnels_shutdown(&self) {
        let tasks: Vec<_> = {
            let mut inner = self.tunnels.inner.lock().unwrap();
            inner.stopping = true;
            inner
                .open
                .iter_mut()
                .filter_map(|e| {
                    e.stop.send_replace(true);
                    e.task.take()
                })
                .collect()
        };
        for task in tasks {
            let _ = task.await;
        }
    }

    /// Changes the row of an open tunnel and tells the apps.
    fn tunnel_update(&self, id: &str, change: impl FnOnce(&mut Tunnel)) {
        let mut inner = self.tunnels.inner.lock().unwrap();
        if let Some(entry) = inner.open.iter_mut().find(|e| e.tunnel.id == id) {
            change(&mut entry.tunnel);
            drop(inner);
            self.tunnels_changed();
        }
    }

    /// The local port of the next try. One that Core chose and that never worked is replaced when
    /// it is not to be had: the owner's configuration forwards it, or somebody took it.
    fn tunnel_port(&self, id: &str, opened: bool) -> Option<(u16, String, u16)> {
        let mut inner = self.tunnels.inner.lock().unwrap();
        let mut avoid = held(&inner, id);
        let entry = inner.open.iter_mut().find(|e| e.tunnel.id == id)?;
        let mut port = entry.tunnel.local_port?;
        avoid.extend(&entry.tunnel.also_forwards);
        if !opened && !entry.named && (avoid.contains(&port) || !is_free(port)) {
            port = pick(port, &avoid).unwrap_or(port);
            entry.tunnel.local_port = Some(port);
        }
        let target = entry.tunnel.target_host.clone();
        Some((port, target, entry.tunnel.target_port))
    }

    /// Runs one `ssh` until it ends or Core ends it.
    async fn tunnel_run(
        &self,
        id: &str,
        argv: &[String],
        port: u16,
        stop: &mut watch::Receiver<bool>,
    ) -> Ran {
        let mut command = Command::new(&argv[0]);
        switchyard_proto::process::close_inherited_fds(command.as_std_mut());
        let spawned = command
            .args(&argv[1..])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn();
        let mut child = match spawned {
            Ok(child) => child,
            Err(e) => {
                return Ran::Ended {
                    reason: format!("ssh could not be started: {e}"),
                    opened: false,
                }
            }
        };
        let pid = child.id().unwrap_or_default();
        let noted = ProcId::of(pid);
        if let Some(noted) = noted {
            let mut inner = self.tunnels.inner.lock().unwrap();
            inner.procs.push(noted);
            self.tunnels.note(&inner);
        }
        let said = Arc::new(Mutex::new(VecDeque::new()));
        let mut reading = child.stderr.take().map(|stderr| {
            let said = said.clone();
            tokio::spawn(async move {
                let mut lines = BufReader::new(stderr).split(b'\n');
                while let Ok(Some(line)) = lines.next_segment().await {
                    let line = String::from_utf8_lossy(&line);
                    let line: String = line.trim().chars().take(300).collect();
                    if !line.is_empty() {
                        let mut said = said.lock().unwrap();
                        said.push_back(line);
                        if said.len() > 20 {
                            said.pop_front();
                        }
                    }
                }
            })
        });
        let mut opened = false;
        let status = loop {
            tokio::select! {
                status = child.wait() => break status,
                _ = stopping(stop) => {
                    if let Some(noted) = noted {
                        noted.end(END_WAIT).await;
                    }
                    // Still ours until it is collected here, so no other can be hit.
                    let _ = child.kill().await;
                    if let Some(noted) = noted {
                        self.tunnel_proc_gone(noted);
                    }
                    return Ran::Stopped;
                }
                _ = tokio::time::sleep(LOOK), if !opened => {
                    // Its own listener: another program's on the same port does not count.
                    let ours = switchyard_workspace::running::listeners(pid)
                        .iter()
                        .any(|l| l.port == port && l.address == "127.0.0.1");
                    if ours && answers(port) {
                        opened = true;
                        let now = self.now();
                        self.tunnel_update(id, |t| {
                            t.state = TunnelState::Open;
                            t.since = Some(now);
                            t.tries = None;
                            t.reason = None;
                        });
                        self.tunnel_opened(id);
                    }
                }
            }
        };
        if let Some(noted) = noted {
            self.tunnel_proc_gone(noted);
        }
        // A program that `ssh` started may hold the pipe open.
        if let Some(reading) = reading.as_mut() {
            if tokio::time::timeout(Duration::from_secs(1), &mut *reading)
                .await
                .is_err()
            {
                reading.abort();
            }
        }
        let words = reason(&said.lock().unwrap());
        let reason = words.unwrap_or_else(|| match status {
            Ok(status) => format!("ssh ended ({status})"),
            Err(e) => format!("ssh was lost: {e}"),
        });
        Ran::Ended { reason, opened }
    }

    /// The port it works on is the one to offer later.
    fn tunnel_opened(&self, id: &str) {
        let mut inner = self.tunnels.inner.lock().unwrap();
        let port = inner.open.iter().find(|e| e.tunnel.id == id);
        let Some(port) = port.map(|e| e.tunnel.local_port) else {
            return;
        };
        if let Some(kept) = inner.remembered.iter_mut().find(|t| t.id == id) {
            kept.local_port = port;
            self.tunnels.keep(&inner);
        }
    }
}

/// Until Core ends the tunnel.
async fn stopping(stop: &mut watch::Receiver<bool>) {
    let _ = stop.wait_for(|stop| *stop).await;
}

/// The ports the owner's own configuration forwards for this host. `-G` connects to nothing; a
/// `Match exec` of theirs may still take its time.
async fn own_forwards(options: &SshOptions, ssh_target: &str) -> Vec<u16> {
    let Ok(argv) = tunnel_argv(ssh_target, options, None) else {
        return Vec::new();
    };
    let mut command = Command::new(&argv[0]);
    switchyard_proto::process::close_inherited_fds(command.as_std_mut());
    let asked = command
        .args(&argv[1..])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .output();
    match tokio::time::timeout(Duration::from_secs(10), asked).await {
        Ok(Ok(out)) if out.status.success() => {
            local_forwards(&String::from_utf8_lossy(&out.stdout))
        }
        _ => Vec::new(),
    }
}

/// One tunnel from `connecting` until Core ends it or it is lost.
async fn supervise(
    engine: Arc<Engine>,
    id: String,
    ssh_target: String,
    mut stop: watch::Receiver<bool>,
) {
    let options = SshOptions {
        program: engine.cfg.ssh_binary.to_string_lossy().into_owned(),
        ..SshOptions::default()
    };
    let forwards = tokio::select! {
        forwards = own_forwards(&options, &ssh_target) => forwards,
        _ = stopping(&mut stop) => return,
    };
    let mut host = String::new();
    engine.tunnel_update(&id, |t| {
        t.also_forwards = forwards;
        host = t.host.clone();
    });
    let (mut tries, mut opened, mut why) = (0, false, None);
    while !*stop.borrow() {
        // While the link is down a try is only waited out.
        if tries == 0 || engine.host_connected(&host) {
            let Some((port, target, target_port)) = engine.tunnel_port(&id, opened) else {
                return;
            };
            let forward = Some((port, target.as_str(), target_port));
            let ran = match tunnel_argv(&ssh_target, &options, forward) {
                Ok(argv) => engine.tunnel_run(&id, &argv, port, &mut stop).await,
                Err(e) => Ran::Ended {
                    reason: e.to_string(),
                    opened: false,
                },
            };
            match ran {
                Ran::Stopped => return,
                Ran::Ended {
                    reason,
                    opened: now,
                } => {
                    why = Some(reason);
                    if now {
                        (opened, tries) = (true, 0);
                    }
                }
            }
        }
        let lost = tries == TRIES;
        tries += u32::from(!lost);
        let reason = why.clone();
        engine.tunnel_update(&id, |t| {
            t.state = match lost {
                true => TunnelState::Lost,
                false => TunnelState::Reconnecting,
            };
            t.since = None;
            t.tries = Some(tries);
            t.reason = reason;
        });
        if lost {
            return;
        }
        tokio::select! {
            _ = tokio::time::sleep(engine.cfg.tunnel_retry) => {}
            _ = stopping(&mut stop) => return,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_reason_of_a_forward_that_failed_is_the_line_that_says_why() {
        let said = |lines: &[&str]| reason(&lines.iter().map(|l| l.to_string()).collect());
        assert_eq!(
            said(&[
                "bind [127.0.0.1]:5432: Address already in use",
                "channel_setup_fwd_listener_tcpip: cannot listen to port: 5432",
                "Could not request local forwarding."
            ])
            .unwrap(),
            "bind [127.0.0.1]:5432: Address already in use"
        );
        assert_eq!(
            said(&["a", "Host key verification failed."]).unwrap(),
            "Host key verification failed."
        );
        assert_eq!(said(&[]), None);
    }

    #[test]
    fn a_port_only_the_system_may_use_gets_one_in_the_thousands() {
        // Linux can be set to let everybody bind low ports.
        if TcpListener::bind(loopback(443))
            .is_err_and(|e| e.kind() == std::io::ErrorKind::PermissionDenied)
        {
            assert!(pick(443, &[]).unwrap() >= 8443);
        }
    }
}
