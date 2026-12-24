//! `tunnels.*`: a local port that reaches a port through a host, each held by one `ssh` of its
//! own. That `ssh` is a master without forwards to which the one port is added through its
//! socket, so that nothing of the owner's SSH configuration is opened. Every process is noted with its start time, so that it, and no other, can be ended, also
//! by the next Core after this one was killed.

use super::procs::ProcId;
use super::*;
use std::collections::VecDeque;
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::os::unix::fs::FileTypeExt;
use std::path::Path;
use std::process::Stdio;
use std::time::{Duration, Instant};
use switchyard_proto::{Tunnel, TunnelOpen, TunnelState, Tunnels, LOCAL_HOST};
use switchyard_runner::ssh::{forward_argv, tunnel_argv, SshOptions};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;

const MOST_OPEN: usize = 50;
const MOST_EARLIER: usize = 20;
const TRIES: u32 = 5;
const MOST_NAME: usize = 100;
/// The longest path a unix socket can have, and what `ssh` adds to it while it binds.
const SOCKET_PATH: usize = 103;
const SOCKET_ADDS: usize = 17;
const UNREADABLE: &str = "Switchyard could not read its note of running tunnels: an ssh of an \
    earlier tunnel may still run.";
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
    /// The local port it last listened on.
    open_on: Option<u16>,
    stop: watch::Sender<bool>,
    task: Option<tokio::task::JoinHandle<()>>,
}

#[derive(Default)]
pub(crate) struct TunnelsState {
    inner: Mutex<Inner>,
    kept: PathBuf,
    noted: PathBuf,
    /// Where the sockets of the masters are.
    sockets: PathBuf,
    /// The note of an earlier Core's processes could not be understood.
    unreadable: bool,
    /// When `tunnels_changed` was last sent, and whether one waits to be.
    told: Mutex<(Option<Instant>, bool)>,
}

impl TunnelsState {
    pub(crate) fn load(data_dir: &Path) -> TunnelsState {
        let kept = data_dir.join("tunnels.json");
        let noted = data_dir.join("tunnel_procs.json");
        let unreadable = match std::fs::read(&noted) {
            Ok(text) => serde_json::from_slice::<Vec<ProcId>>(&text).is_err(),
            Err(e) => e.kind() != std::io::ErrorKind::NotFound,
        };
        let inner = Inner {
            remembered: super::own_file::read(&kept),
            procs: super::own_file::read(&noted),
            ..Inner::default()
        };
        TunnelsState {
            inner: Mutex::new(inner),
            kept,
            noted,
            sockets: socket_folder(data_dir),
            unreadable,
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
        let mut notes = vec![NOTE.to_string()];
        if self.unreadable {
            notes.push(UNREADABLE.into());
        }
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
            notes,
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

/// The folder of the masters' sockets: in the data folder, or, where its path is too long for a
/// socket, one of its own under `/tmp`.
fn socket_folder(data_dir: &Path) -> PathBuf {
    let own = data_dir.join("ssh");
    // `/`, eight characters and what `ssh` adds.
    if own.as_os_str().len() + 9 + SOCKET_ADDS <= SOCKET_PATH {
        return own;
    }
    let of = ring::digest::digest(
        &ring::digest::SHA256,
        data_dir.as_os_str().as_encoded_bytes(),
    );
    let of: String = of.as_ref()[..4]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let uid = switchyard_runner::secure_socket::current_uid();
    PathBuf::from(format!("/tmp/switchyard-ssh-{uid}-{of}"))
}

/// Removes what masters that were killed left in their folder: sockets, never another file, and
/// nothing when the folder is not Core's own (a link, another user's, open to others).
fn remove_sockets(folder: &Path) {
    if folder.symlink_metadata().is_err()
        || switchyard_runner::secure_socket::private_dir(folder).is_err()
    {
        return;
    }
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        if entry.file_type().is_ok_and(|t| t.is_socket()) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// What one master wrote to its error output.
struct Heard {
    /// The last lines.
    said: VecDeque<String>,
    /// The first line that says the login cannot work, however often it is tried.
    hopeless: Option<String>,
    bound: Vec<String>,
    /// The last connection through the tunnel that could not be made.
    problem: watch::Sender<String>,
}

fn is_hopeless(line: &str) -> bool {
    [
        "Permission denied (",
        "Host key verification failed",
        "Could not resolve hostname",
        "Bad configuration option",
        "unknown option --",
        "illegal option --",
        "Too many authentication failures",
        "Unable to negotiate with",
    ]
    .iter()
    .any(|words| line.contains(words))
}

impl Heard {
    fn new() -> Heard {
        Heard {
            said: VecDeque::new(),
            hopeless: None,
            bound: Vec::new(),
            problem: watch::channel(String::new()).0,
        }
    }

    fn hear(&mut self, line: &str) {
        let line: String = line.trim().chars().take(300).collect();
        // Said of one connection through the tunnel; the tunnel itself goes on.
        if let Some((_, why)) = line.split_once("open failed: ") {
            self.problem.send_replace(why.to_string());
            return;
        }
        if line.is_empty() || line.starts_with("mux_") {
            return;
        }
        if line.starts_with("bind [") && self.bound.len() < 10 {
            self.bound.push(line.clone());
        }
        if self.hopeless.is_none() && is_hopeless(&line) {
            self.hopeless = Some(line.clone());
        }
        self.said.push_back(line);
        if self.said.len() > 20 {
            self.said.pop_front();
        }
    }

    /// The line that says why the port could not be listened on.
    fn refused(&self, port: u16) -> Option<String> {
        let start = format!("bind [127.0.0.1]:{port}:");
        self.bound.iter().find(|l| l.starts_with(&start)).cloned()
    }
}

enum Ran {
    /// Core ended it.
    Stopped,
    /// No `ssh` can be started here: another try would find the same.
    Unusable(String),
    Ended {
        reason: String,
        opened: bool,
        /// Its own local port could not be bound.
        taken: bool,
        /// Trying again cannot help.
        hopeless: bool,
    },
}

fn failed(reason: String) -> Ran {
    Ran::Ended {
        reason,
        opened: false,
        taken: false,
        hopeless: false,
    }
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
        remove_sockets(&self.tunnels.sockets);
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
        let name = p
            .name
            .map(|n| n.trim().to_string())
            .filter(|n| !n.is_empty());
        if name.as_ref().is_some_and(|n| n.chars().count() > MOST_NAME) {
            return Err(invalid("A name has at most 100 characters."));
        }
        let mut tunnel = Tunnel {
            id: uuid::Uuid::new_v4().to_string(),
            name,
            host: host.name,
            target_host,
            target_port: p.target_port,
            local_port: None,
            state: TunnelState::Connecting,
            since: None,
            tries: None,
            reason: None,
        };
        {
            let mut inner = self.tunnels.inner.lock().unwrap();
            if inner.stopping {
                return Err(conflict("Switchyard is stopping."));
            }
            // The same target again is the row that is there.
            let there = inner.open.iter().any(|e| {
                e.tunnel.state != TunnelState::Lost
                    && same_target(&e.tunnel, &tunnel)
                    && (p.local_port.is_none() || p.local_port == e.tunnel.local_port)
            });
            if there {
                drop(inner);
                return self.tunnels_list();
            }
            if !self.host_connected(&tunnel.host) {
                return Err(rpc(
                    error_code::CONNECTOR_UNREACHABLE,
                    format!("{} is not connected.", tunnel.host),
                ));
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
                open_on: None,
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

    fn tunnel_waits(&self, id: &str, state: TunnelState, tries: Option<u32>, why: Option<String>) {
        self.tunnel_update(id, |t| {
            t.state = state;
            t.since = None;
            t.tries = tries;
            t.reason = why;
        });
    }

    /// The local port of the next try. One that Core chose is replaced when `ssh` could not bind
    /// it, and, while it never worked, when somebody has it.
    fn tunnel_port(&self, id: &str, opened: bool, taken: &[u16]) -> Option<(u16, String, u16)> {
        let mut inner = self.tunnels.inner.lock().unwrap();
        let mut avoid = held(&inner, id);
        let entry = inner.open.iter_mut().find(|e| e.tunnel.id == id)?;
        let mut port = entry.tunnel.local_port?;
        avoid.extend(taken);
        let gone = taken.contains(&port) || (!opened && (avoid.contains(&port) || !is_free(port)));
        if !entry.named && gone {
            port = pick(port, &avoid).unwrap_or(port);
            entry.tunnel.local_port = Some(port);
        }
        let target = entry.tunnel.target_host.clone();
        Some((port, target, entry.tunnel.target_port))
    }

    /// Runs one master until it ends or Core ends it, and adds the forward to it.
    async fn tunnel_run(
        &self,
        id: &str,
        options: &SshOptions,
        ssh_target: &str,
        forward: (u16, &str, u16),
        stop: &mut watch::Receiver<bool>,
    ) -> Ran {
        let folder = &self.tunnels.sockets;
        if let Err(e) = switchyard_runner::secure_socket::private_dir(folder) {
            return Ran::Unusable(format!("The folder for ssh's socket cannot be used: {e}"));
        }
        let name = uuid::Uuid::new_v4().simple().to_string();
        let socket = folder.join(&name[..8]);
        // A master that finds something there runs on without its socket.
        let _ = std::fs::remove_file(&socket);
        let Some(path) = socket.to_str() else {
            return failed("The path of ssh's socket is not text.".into());
        };
        let argv = match tunnel_argv(ssh_target, options, path) {
            Ok(argv) => argv,
            Err(e) => return failed(e.to_string()),
        };
        let asking = forward_argv(options, path, forward);
        let ran = self.tunnel_master(id, &argv, &asking, &socket, forward, stop);
        let ran = ran.await;
        let _ = std::fs::remove_file(&socket);
        ran
    }

    async fn tunnel_master(
        &self,
        id: &str,
        argv: &[String],
        asking: &[String],
        socket: &Path,
        (port, target, target_port): (u16, &str, u16),
        stop: &mut watch::Receiver<bool>,
    ) -> Ran {
        let spawned = program(argv)
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn();
        let mut child = match spawned {
            Ok(child) => child,
            Err(e) => return failed(format!("ssh could not be started: {e}")),
        };
        let pid = child.id().unwrap_or_default();
        let noted = ProcId::of(pid);
        if let Some(noted) = noted {
            let mut inner = self.tunnels.inner.lock().unwrap();
            inner.procs.push(noted);
            self.tunnels.note(&inner);
        }
        let heard = Arc::new(Mutex::new(Heard::new()));
        let mut problem = heard.lock().unwrap().problem.subscribe();
        let mut reading = child.stderr.take().map(|stderr| {
            let heard = heard.clone();
            tokio::spawn(async move {
                let mut lines = BufReader::new(stderr).split(b'\n');
                while let Ok(Some(line)) = lines.next_segment().await {
                    let line = String::from_utf8_lossy(&line);
                    heard.lock().unwrap().hear(&line);
                }
            })
        });
        let started = Instant::now();
        let (mut forwarded, mut opened) = (false, false);
        // What `ssh` ended with by itself, or why Core gives this try up.
        let (status, given_up, taken) = loop {
            tokio::select! {
                status = child.wait() => break (Some(status), None, false),
                _ = stopping(stop) => {
                    self.tunnel_end_child(noted, &mut child).await;
                    return Ran::Stopped;
                }
                Ok(()) = problem.changed(), if opened => {
                    let why = problem.borrow_and_update().clone();
                    self.tunnel_problem(id, target, target_port, &why);
                }
                _ = tokio::time::sleep(LOOK), if !opened => {
                    // The socket is there once the master has logged in.
                    if !forwarded && socket.exists() {
                        let mut command = program(asking);
                        let answer = tokio::time::timeout(self.cfg.tunnel_wait, command.output());
                        let answer = tokio::select! {
                            answer = answer => answer,
                            _ = stopping(stop) => continue,
                        };
                        match answer {
                            Ok(Ok(out)) if out.status.success() => forwarded = true,
                            Ok(Ok(out)) => {
                                let words = String::from_utf8_lossy(&out.stderr);
                                let taken = words.contains("forwarding request failed");
                                // The master says why, and it may not have been read yet.
                                let mut why = None;
                                for _ in 0..10 {
                                    why = heard.lock().unwrap().refused(port);
                                    if why.is_some() || !taken {
                                        break;
                                    }
                                    tokio::time::sleep(Duration::from_millis(50)).await;
                                }
                                let words = words.lines().next().unwrap_or("ssh did not forward");
                                break (None, Some(why.unwrap_or_else(|| words.into())), taken);
                            }
                            Ok(Err(e)) => {
                                break (None, Some(format!("ssh could not be started: {e}")), false)
                            }
                            Err(_) => {}
                        }
                    }
                    // Its own listener: another program's on the same port does not count.
                    let ours = forwarded
                        && switchyard_workspace::running::listeners(pid)
                            .iter()
                            .any(|l| l.port == port && l.address == "127.0.0.1");
                    if ours && answers(port) {
                        opened = true;
                        self.tunnel_is_open(id, port);
                    } else if started.elapsed() >= self.cfg.tunnel_wait {
                        break (None, Some("The local port did not answer in time.".into()), false);
                    }
                }
            }
        };
        match status {
            Some(_) => {
                if let Some(noted) = noted {
                    self.tunnel_proc_gone(noted);
                }
            }
            None => self.tunnel_end_child(noted, &mut child).await,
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
        let (hopeless, last) = {
            let heard = heard.lock().unwrap();
            (heard.hopeless.clone(), heard.said.back().cloned())
        };
        let reason = given_up
            .or_else(|| hopeless.clone())
            .or(last)
            .unwrap_or_else(|| match status {
                Some(Ok(status)) => format!("ssh ended ({status})"),
                Some(Err(e)) => format!("ssh was lost: {e}"),
                None => "ssh ended".into(),
            });
        Ran::Ended {
            reason,
            opened,
            taken,
            hopeless: hopeless.is_some(),
        }
    }

    /// A connection through an open tunnel was not made at the far end.
    fn tunnel_problem(&self, id: &str, target: &str, port: u16, why: &str) {
        let at = self.now().with_timezone(&chrono::Local).format("%H:%M");
        let said = match why.starts_with("connect failed: Connection refused") {
            true => format!("{target}:{port} refused the connection at {at}"),
            false => format!("{target}:{port} could not be reached at {at}: {why}"),
        };
        self.tunnel_update(id, |t| t.reason = Some(said));
    }

    async fn tunnel_end_child(&self, noted: Option<ProcId>, child: &mut tokio::process::Child) {
        if let Some(noted) = noted {
            noted.end(END_WAIT).await;
        }
        // Still ours until it is collected here, so no other can be hit.
        let _ = child.kill().await;
        if let Some(noted) = noted {
            self.tunnel_proc_gone(noted);
        }
    }

    /// The local port answers. A row that had another one says so.
    fn tunnel_is_open(&self, id: &str, port: u16) {
        let now = self.now();
        let mut inner = self.tunnels.inner.lock().unwrap();
        let Some(entry) = inner.open.iter_mut().find(|e| e.tunnel.id == id) else {
            return;
        };
        let moved_from = entry.open_on.replace(port).filter(|p| *p != port);
        let t = &mut entry.tunnel;
        t.state = TunnelState::Open;
        t.since = Some(now);
        t.tries = None;
        t.reason = moved_from.map(|port| format!("moved from {port}"));
        drop(inner);
        self.tunnel_opened(id);
        self.tunnels_changed();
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

/// A child that gets nothing of Core's and dies with its handle.
fn program(argv: &[String]) -> Command {
    let mut command = Command::new(&argv[0]);
    switchyard_proto::process::close_inherited_fds(command.as_std_mut());
    command
        .args(&argv[1..])
        .stdin(Stdio::null())
        .kill_on_drop(true);
    command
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
    let mut host = String::new();
    engine.tunnel_update(&id, |t| host = t.host.clone());
    let (mut tries, mut why) = (0, None);
    let mut opened = false;
    // The ports it could not bind.
    let mut taken = Vec::new();
    let glance = engine.cfg.tunnel_retry.min(Duration::from_secs(1));
    while !*stop.borrow() {
        // While the link is down nothing is tried and nothing counted: a sleep of the computer
        // or an outage may take any time.
        if !engine.host_connected(&host) {
            engine.tunnel_waits(&id, TunnelState::Reconnecting, None, why.clone());
            while !engine.host_connected(&host) {
                tokio::select! {
                    _ = tokio::time::sleep(glance) => {}
                    _ = stopping(&mut stop) => return,
                }
            }
            tries = 0;
        }
        let Some((port, target, target_port)) = engine.tunnel_port(&id, opened, &taken) else {
            return;
        };
        let forward = (port, target.as_str(), target_port);
        let ran = engine.tunnel_run(&id, &options, &ssh_target, forward, &mut stop);
        let (reason, now, refused, hopeless) = match ran.await {
            Ran::Stopped => return,
            Ran::Unusable(reason) => {
                engine.tunnel_waits(&id, TunnelState::Lost, None, Some(reason));
                return;
            }
            Ran::Ended {
                reason,
                opened,
                taken,
                hopeless,
            } => (reason, opened, taken, hopeless),
        };
        why = Some(reason);
        if refused {
            taken.push(port);
        }
        if now {
            (opened, tries) = (true, 0);
        }
        // A login that cannot work is not repeated: the server would shut this address out, for
        // Core's link and the owner's terminal too.
        if hopeless && !opened {
            engine.tunnel_waits(&id, TunnelState::Lost, None, why);
            return;
        }
        if !engine.host_connected(&host) {
            continue;
        }
        if tries == TRIES {
            engine.tunnel_waits(&id, TunnelState::Lost, Some(tries), why);
            return;
        }
        tries += 1;
        engine.tunnel_waits(&id, TunnelState::Reconnecting, Some(tries), why.clone());
        // Twice as long each time, but not past the moment the link goes down.
        let until = tokio::time::Instant::now() + engine.cfg.tunnel_retry * (1 << (tries - 1));
        while tokio::time::Instant::now() < until && engine.host_connected(&host) {
            let next = until.min(tokio::time::Instant::now() + glance);
            tokio::select! {
                _ = tokio::time::sleep_until(next) => {}
                _ = stopping(&mut stop) => return,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_ssh_says_is_sorted() {
        let mut heard = Heard::new();
        for line in [
            "bind [127.0.0.1]:8080: Address already in use",
            "channel_setup_fwd_listener_tcpip: cannot listen to port: 8080",
            "mux_master_process_open_fwd: requested local forward failed",
            "channel 1: open failed: connect failed: Connection refused",
        ] {
            heard.hear(line);
        }
        assert_eq!(
            heard.refused(8080).unwrap(),
            "bind [127.0.0.1]:8080: Address already in use"
        );
        assert_eq!(heard.refused(80), None);
        assert_eq!(
            *heard.problem.borrow(),
            "connect failed: Connection refused"
        );
        assert_eq!(heard.said.len(), 2);
        assert_eq!(heard.hopeless, None);
        heard.hear("u@box: Permission denied (publickey).");
        heard.hear("Connection closed by UNKNOWN port 65535");
        assert_eq!(
            heard.hopeless.as_deref(),
            Some("u@box: Permission denied (publickey).")
        );
    }

    #[test]
    fn a_socket_path_that_would_be_too_long_is_put_under_tmp() {
        let short = Path::new("/Users/sam/Library/Application Support/Switchyard");
        assert_eq!(socket_folder(short), short.join("ssh"));
        let long = PathBuf::from(format!("/Users/{}/data", "n".repeat(90)));
        let folder = socket_folder(&long);
        assert!(folder.starts_with("/tmp"), "{folder:?}");
        assert!(folder.as_os_str().len() + 9 + SOCKET_ADDS <= SOCKET_PATH);
        assert_ne!(folder, socket_folder(&long.join("other")));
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
