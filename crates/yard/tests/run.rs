//! `yard run` against a fake Core, with a real pty and fake CLI scripts.

use serde_json::{json, Value};
use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Write};
use std::os::fd::{FromRawFd, OwnedFd, RawFd};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::os::unix::process::CommandExt;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

// ---------------------------------------------------------------- helpers

fn wait_until(what: &str, secs: u64, mut cond: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < end {
        if cond() {
            return;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    panic!("timed out waiting for {what}");
}

fn alive(pid: i32) -> bool {
    // SAFETY: signal 0 only checks existence.
    unsafe { libc::kill(pid, 0) == 0 }
}

/// Arguments and environment of a process of ours, as one text (the system's own `ps` no longer
/// shows environments on recent macOS).
fn arguments_and_environment(pid: i32) -> String {
    #[cfg(target_os = "linux")]
    {
        let read = |f: &str| std::fs::read(format!("/proc/{pid}/{f}")).unwrap_or_default();
        let mut raw = read("cmdline");
        raw.extend(read("environ"));
        String::from_utf8_lossy(&raw).into_owned()
    }
    #[cfg(target_os = "macos")]
    {
        let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid];
        let mut size: libc::size_t = 0;
        // SAFETY: the first call only asks for the size, the second fills a buffer of that size.
        unsafe {
            libc::sysctl(
                mib.as_mut_ptr(),
                3,
                std::ptr::null_mut(),
                &mut size,
                std::ptr::null_mut(),
                0,
            );
            let mut buf = vec![0u8; size];
            let rc = libc::sysctl(
                mib.as_mut_ptr(),
                3,
                buf.as_mut_ptr().cast(),
                &mut size,
                std::ptr::null_mut(),
                0,
            );
            assert_eq!(rc, 0, "KERN_PROCARGS2 of {pid}");
            buf.truncate(size);
            String::from_utf8_lossy(&buf).into_owned()
        }
    }
}

/// A fake agent CLI: `#!/bin/sh` plus the body.
fn script(dir: &Path, name: &str, body: &str) -> String {
    let path = dir.join(name);
    std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path.to_string_lossy().into_owned()
}

fn read_file(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_default()
}

fn launch(run_id: &str, generation: u64, argv: Vec<String>, env: Value) -> Value {
    json!({
        "run_id": run_id, "generation": generation, "kind": "local", "argv": argv,
        "env": env, "cwd": "/",
        "stop": {"term_wait_ms": 1000, "kill_wait_ms": 500}
    })
}

fn base_env() -> Value {
    json!({"PATH": "/usr/bin:/bin"})
}

// ---------------------------------------------------------------- fake Core

#[derive(Default)]
struct CoreState {
    requests: Mutex<Vec<(usize, Value)>>,
    claims: Mutex<VecDeque<Result<Value, (i64, String)>>>,
    conns: Mutex<Vec<(usize, UnixStream)>>,
    next_conn: AtomicUsize,
    /// Core answers a request with this method only after so long.
    slow: Mutex<Option<(&'static str, Duration)>>,
}

struct FakeCore {
    path: PathBuf,
    state: Arc<CoreState>,
    stop: Arc<AtomicBool>,
    accept: Option<JoinHandle<()>>,
}

impl FakeCore {
    fn start(path: &Path, state: Arc<CoreState>) -> Self {
        let listener = UnixListener::bind(path).unwrap();
        listener.set_nonblocking(true).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let (st, sp) = (state.clone(), stop.clone());
        let accept = std::thread::spawn(move || {
            while !sp.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        stream.set_nonblocking(false).unwrap();
                        serve(stream, st.clone());
                    }
                    Err(_) => std::thread::sleep(Duration::from_millis(10)),
                }
            }
        });
        Self {
            path: path.to_path_buf(),
            state,
            stop,
            accept: Some(accept),
        }
    }

    /// Core goes away: no listener, every connection closed.
    fn stop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(h) = self.accept.take() {
            h.join().unwrap();
        }
        for (_, s) in self.state.conns.lock().unwrap().drain(..) {
            let _ = s.shutdown(std::net::Shutdown::Both);
        }
        let _ = std::fs::remove_file(&self.path);
    }

    fn queue(&self, launch: Value) {
        self.state.claims.lock().unwrap().push_back(Ok(launch));
    }

    fn answers_late(&self, method: &'static str, secs: u64) {
        *self.state.slow.lock().unwrap() = Some((method, Duration::from_secs(secs)));
    }

    /// Sends a notification on the newest connection.
    fn push(&self, method: &str) {
        self.push_with(method, json!({}));
    }

    fn push_with(&self, method: &str, params: Value) {
        let conns = self.state.conns.lock().unwrap();
        let (_, stream) = conns.last().expect("no connection");
        let mut w = stream;
        writeln!(
            w,
            "{}",
            json!({"jsonrpc": "2.0", "method": method, "params": params})
        )
        .unwrap();
    }

    fn requests(&self, method: &str) -> Vec<Value> {
        self.state
            .requests
            .lock()
            .unwrap()
            .iter()
            .filter(|(_, r)| r["method"] == method)
            .map(|(_, r)| r["params"].clone())
            .collect()
    }

    fn wait_request(&self, method: &str, n: usize) -> Value {
        wait_until(method, 20, || self.requests(method).len() >= n);
        self.requests(method)[n - 1].clone()
    }
}

fn serve(stream: UnixStream, state: Arc<CoreState>) {
    let id = state.next_conn.fetch_add(1, Ordering::SeqCst);
    state
        .conns
        .lock()
        .unwrap()
        .push((id, stream.try_clone().unwrap()));
    std::thread::spawn(move || {
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut writer = stream;
        let mut line = String::new();
        while reader.read_line(&mut line).unwrap_or(0) > 0 {
            let req: Value = serde_json::from_str(&line).unwrap();
            line.clear();
            state.requests.lock().unwrap().push((id, req.clone()));
            let slow = *state.slow.lock().unwrap();
            if let Some((method, delay)) = slow {
                if req["method"] == method {
                    std::thread::sleep(delay);
                }
            }
            let reply = match req["method"].as_str().unwrap() {
                "runs.claim" => match state.claims.lock().unwrap().pop_front() {
                    Some(Ok(l)) => json!({"jsonrpc": "2.0", "id": req["id"], "result": l}),
                    Some(Err((c, m))) => {
                        json!({"jsonrpc": "2.0", "id": req["id"], "error": {"code": c, "message": m}})
                    }
                    None => json!({"jsonrpc": "2.0", "id": req["id"],
                        "error": {"code": -32005, "message": "nothing is offered"}}),
                },
                "system.ping" => json!({"jsonrpc": "2.0", "id": req["id"],
                    "result": {"version": "t", "capabilities": ["direct_terminal"]}}),
                _ => json!({"jsonrpc": "2.0", "id": req["id"], "result": {}}),
            };
            if writeln!(writer, "{reply}").is_err() {
                break;
            }
        }
    });
}

// ---------------------------------------------------------------- pty and yard

struct Pty {
    master: RawFd,
    out: Arc<Mutex<Vec<u8>>>,
    stop: Arc<AtomicBool>,
    reader: Option<JoinHandle<()>>,
}

/// A copy that other processes spawned by parallel tests do not inherit.
fn dup(fd: RawFd) -> OwnedFd {
    // SAFETY: duplicating a valid descriptor.
    unsafe { OwnedFd::from_raw_fd(libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, 3)) }
}

impl Pty {
    fn hangup(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(h) = self.reader.take() {
            h.join().unwrap();
        }
        if self.master >= 0 {
            // SAFETY: closing our own master end.
            unsafe { libc::close(self.master) };
            self.master = -1;
        }
    }
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.out.lock().unwrap()).into_owned()
    }
    fn set_size(&self, rows: u16, cols: u16) {
        let ws = libc::winsize {
            ws_row: rows,
            ws_col: cols,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        // SAFETY: valid master descriptor and winsize.
        unsafe { libc::ioctl(self.master, libc::TIOCSWINSZ as _, &ws) };
    }
    fn foreground_group(&self) -> i32 {
        // SAFETY: valid master descriptor.
        unsafe { libc::tcgetpgrp(self.master) }
    }
}

impl Drop for Pty {
    fn drop(&mut self) {
        self.hangup();
    }
}

struct Yard {
    child: Child,
    pty: Pty,
}

impl Yard {
    fn pid(&self) -> i32 {
        self.child.id() as i32
    }
    fn wait(&mut self, secs: u64) -> std::process::ExitStatus {
        let end = Instant::now() + Duration::from_secs(secs);
        loop {
            if let Some(s) = self.child.try_wait().unwrap() {
                return s;
            }
            assert!(
                Instant::now() < end,
                "yard run did not end; it showed: {:?}",
                self.pty.text()
            );
            std::thread::sleep(Duration::from_millis(25));
        }
    }
}

impl Drop for Yard {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn app_env(home: &Path) -> Vec<(String, String)> {
    [
        ("PATH", "/usr/bin:/bin"),
        ("HOME", home.to_str().unwrap()),
        ("TERM", "xterm-256color"),
        ("COLORTERM", "truecolor"),
        ("LC_ALL", "C"),
        ("LANG", "C"),
        // things of the app that the agent must never see
        ("AWS_SECRET_ACCESS_KEY", "app-only-secret"),
        ("SOME_PERSONAL_TOKEN", "app-only-token"),
    ]
    .iter()
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .collect()
}

fn spawn_yard(socket: &Path, args: &[&str], env: &[(String, String)]) -> Yard {
    spawn_yard_with(Some(socket), args, env)
}

fn spawn_yard_with(socket: Option<&Path>, args: &[&str], env: &[(String, String)]) -> Yard {
    let (mut master, mut slave) = (0, 0);
    // SAFETY: out-pointers are valid; null termios and winsize are allowed.
    let rc = unsafe {
        libc::openpty(
            &mut master,
            &mut slave,
            std::ptr::null_mut(),
            std::ptr::null_mut::<u8>() as _,
            std::ptr::null_mut::<u8>() as _,
        )
    };
    assert_eq!(rc, 0);
    // SAFETY: marking our own descriptors close-on-exec, so no child holds the master.
    unsafe {
        libc::fcntl(master, libc::F_SETFD, libc::FD_CLOEXEC);
        libc::fcntl(slave, libc::F_SETFD, libc::FD_CLOEXEC);
    }
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_yard"));
    if let Some(socket) = socket {
        cmd.arg("--socket").arg(socket);
    }
    cmd.args(args);
    cmd.env_clear().envs(env.iter().map(|(k, v)| (k, v)));
    cmd.stdin(Stdio::from(dup(slave)))
        .stdout(Stdio::from(dup(slave)))
        .stderr(Stdio::from(dup(slave)));
    // SAFETY: only async-signal-safe calls (setsid, ioctl).
    unsafe {
        cmd.pre_exec(|| {
            libc::setsid();
            libc::ioctl(0, libc::TIOCSCTTY as _, 0);
            Ok(())
        });
    }
    let child = cmd.spawn().unwrap();
    // SAFETY: the parent no longer needs the slave.
    unsafe { libc::close(slave) };
    let pty_master = master;
    let out = Arc::new(Mutex::new(Vec::new()));
    let stop = Arc::new(AtomicBool::new(false));
    let reader_fd = dup(master);
    let (o, s) = (out.clone(), stop.clone());
    let reader = std::thread::spawn(move || {
        use std::os::fd::AsRawFd;
        let fd = reader_fd.as_raw_fd();
        let mut buf = [0u8; 4096];
        while !s.load(Ordering::SeqCst) {
            let mut p = libc::pollfd {
                fd,
                events: libc::POLLIN,
                revents: 0,
            };
            // SAFETY: valid pollfd.
            let n = unsafe { libc::poll(&mut p, 1, 50) };
            if n > 0 {
                // SAFETY: buffer is valid for its length.
                let r = unsafe { libc::read(fd, buf.as_mut_ptr().cast(), buf.len()) };
                if r > 0 {
                    o.lock().unwrap().extend_from_slice(&buf[..r as usize]);
                } else {
                    std::thread::sleep(Duration::from_millis(20));
                }
            }
        }
    });
    let pty = Pty {
        master: pty_master,
        out,
        stop,
        reader: Some(reader),
    };
    pty.set_size(24, 80);
    Yard { child, pty }
}

struct Rig {
    dir: tempfile::TempDir,
    core: FakeCore,
}

impl Rig {
    fn new() -> Self {
        let dir = tempfile::Builder::new()
            .prefix("yr")
            .tempdir_in("/tmp")
            .unwrap();
        let core = FakeCore::start(&dir.path().join("c.sock"), Arc::new(CoreState::default()));
        Self { dir, core }
    }
    fn p(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }
    fn run(&self, session: &str) -> Yard {
        spawn_yard(
            &self.core.path,
            &["run", session],
            &app_env(self.dir.path()),
        )
    }
    fn cli(&self, name: &str, body: &str) -> String {
        script(self.dir.path(), name, body)
    }
}

fn started_pid(core: &FakeCore, n: usize) -> i32 {
    core.wait_request("runs.started", n)["pid"]
        .as_i64()
        .unwrap() as i32
}

// ---------------------------------------------------------------- tests

#[test]
fn child_gets_only_core_env_plus_terminal_vars() {
    let rig = Rig::new();
    let dump = rig.p("env.txt");
    let cli = rig.cli("cli", "/usr/bin/env > \"$1\"");
    rig.core.queue(launch(
        "r1",
        1,
        vec![cli, dump.to_string_lossy().into()],
        json!({"PATH": "/usr/bin:/bin", "FOO": "bar", "SECRET_TOKEN": "s3cret"}),
    ));
    let mut yard = rig.run("s1");
    assert_eq!(yard.wait(20).code(), Some(0));
    let text = read_file(&dump);
    let mut keys: Vec<&str> = text
        .lines()
        .filter_map(|l| l.split_once('=').map(|(k, _)| k))
        .filter(|k| !["PWD", "SHLVL", "_", "OLDPWD"].contains(k))
        .collect();
    keys.sort();
    assert_eq!(
        keys,
        [
            "COLORTERM",
            "FOO",
            "LANG",
            "LC_ALL",
            "PATH",
            "SECRET_TOKEN",
            "TERM"
        ],
        "{text}"
    );
    assert!(text.contains("TERM=xterm-256color"));
    assert!(!text.contains("app-only"), "the app's own variables leaked");
    let exited = rig.core.wait_request("runs.exited", 1);
    assert_eq!(exited["cause"], "exited");
    assert_eq!(exited["exit_code"], 0);
    assert_eq!(exited["run_id"], "r1");
    assert_eq!(exited["session_id"], "s1");
}

#[test]
fn child_is_foreground_group_and_sees_resize() {
    let rig = Rig::new();
    let log = rig.p("log.txt");
    let cli = rig.cli(
        "cli",
        "trap 'echo winch >> \"$1\"' WINCH\necho ready >> \"$1\"\nwhile :; do sleep 0.1; done",
    );
    rig.core.queue(launch(
        "r1",
        1,
        vec![cli, log.to_string_lossy().into()],
        base_env(),
    ));
    let yard = rig.run("s1");
    wait_until("the CLI", 20, || read_file(&log).contains("ready"));
    let started = rig.core.wait_request("runs.started", 1);
    let (pid, pgid) = (
        started["pid"].as_i64().unwrap(),
        started["pgid"].as_i64().unwrap(),
    );
    assert_eq!(pid, pgid, "the CLI leads its own process group");
    assert_eq!(
        yard.pty.foreground_group() as i64,
        pgid,
        "and owns the terminal"
    );
    assert_ne!(pgid, yard.pid() as i64);
    assert!(started["process_start_time"].as_u64().unwrap() > 1_000_000_000_000_000);
    yard.pty.set_size(40, 120);
    wait_until("SIGWINCH", 10, || read_file(&log).contains("winch"));
    rig.core.push("stop");
    let exited = rig.core.wait_request("runs.exited", 1);
    assert_eq!(exited["cause"], "stopped");
}

#[test]
fn closing_the_pty_stops_child_and_reports_terminal_closed() {
    let rig = Rig::new();
    let log = rig.p("log.txt");
    let cli = rig.cli("cli", "echo ready >> \"$1\"\nwhile :; do sleep 0.1; done");
    rig.core.queue(launch(
        "r1",
        1,
        vec![cli, log.to_string_lossy().into()],
        base_env(),
    ));
    let mut yard = rig.run("s1");
    wait_until("the CLI", 20, || read_file(&log).contains("ready"));
    let pid = started_pid(&rig.core, 1);
    yard.pty.hangup();
    yard.wait(20);
    let exited = rig.core.wait_request("runs.exited", 1);
    assert_eq!(exited["cause"], "terminal_closed");
    assert!(!alive(pid), "the CLI must be gone");
}

/// The CLI sees the end of its input at the same moment and may be gone first. That is still a
/// closed terminal and not an agent that ended by itself.
#[test]
fn a_child_that_ends_with_its_terminal_is_reported_as_terminal_closed() {
    for kind in ["local", "ssh"] {
        for code in [0, 129, 255] {
            let rig = Rig::new();
            let log = rig.p("log.txt");
            let cli = rig.cli(
                "cli",
                &format!(
                    "trap '' HUP\necho ready >> \"$1\"\nwhile read -r x; do :; done\nexit {code}"
                ),
            );
            let mut l = launch("r1", 1, vec![cli, log.to_string_lossy().into()], base_env());
            l["kind"] = json!(kind);
            rig.core.queue(l);
            let mut yard = rig.run("s1");
            wait_until("the CLI", 20, || read_file(&log).contains("ready"));
            started_pid(&rig.core, 1);
            yard.pty.hangup();
            yard.wait(20);
            let exited = rig.core.wait_request("runs.exited", 1);
            assert_eq!(
                exited["cause"], "terminal_closed",
                "{kind}, {code}: {exited}"
            );
            assert_eq!(rig.core.requests("runs.claim").len(), 1);
        }
    }
}

#[test]
fn orphan_left_by_child_is_killed() {
    let rig = Rig::new();
    let (log, orphan_pid) = (rig.p("log.txt"), rig.p("orphan.pid"));
    // The CLI starts a command in its own session and keeps running, as Codex does.
    let cli = rig.cli(
        "cli",
        "perl -MPOSIX -e 'POSIX::setsid(); open(F, \">\", $ARGV[0]); print F $$; close F; exec \"sleep\", \"300\"' \"$1\" &\n\
         echo ready >> \"$2\"\nwhile :; do sleep 0.1; done",
    );
    rig.core.queue(launch(
        "r1",
        1,
        vec![
            cli,
            orphan_pid.to_string_lossy().into(),
            log.to_string_lossy().into(),
        ],
        base_env(),
    ));
    let mut yard = rig.run("s1");
    wait_until("the CLI", 20, || read_file(&log).contains("ready"));
    wait_until("the orphan", 10, || !read_file(&orphan_pid).is_empty());
    let orphan: i32 = read_file(&orphan_pid).trim().parse().unwrap();
    assert!(alive(orphan));
    rig.core.push("stop");
    rig.core.wait_request("runs.exited", 1);
    wait_until("the orphan to die", 10, || !alive(orphan));
    yard.wait(20);
}

#[test]
fn child_that_ignores_term_is_killed_after_the_limit() {
    let rig = Rig::new();
    let log = rig.p("log.txt");
    let cli = rig.cli(
        "cli",
        "trap '' TERM HUP\necho ready >> \"$1\"\nwhile :; do sleep 0.1; done",
    );
    rig.core.queue(launch(
        "r1",
        1,
        vec![cli, log.to_string_lossy().into()],
        base_env(),
    ));
    let mut yard = rig.run("s1");
    wait_until("the CLI", 20, || read_file(&log).contains("ready"));
    let pid = started_pid(&rig.core, 1);
    let asked = Instant::now();
    rig.core.push("stop");
    let exited = rig.core.wait_request("runs.exited", 1);
    assert!(
        asked.elapsed() >= Duration::from_millis(900),
        "gave it its time"
    );
    assert!(asked.elapsed() < Duration::from_secs(6));
    assert_eq!(exited["signal"], 9);
    assert_eq!(exited["cause"], "stopped");
    assert!(!alive(pid));
    yard.wait(20);
}

#[test]
fn restart_runs_the_next_launch_in_the_same_pty_and_restores_modes() {
    let rig = Rig::new();
    let (log, tty) = (rig.p("log.txt"), rig.p("tty"));
    let first = rig.cli(
        "cli1",
        "stty -a | sed 's/-*pendin//' > \"$1.initial\"\nstty raw -echo\nprintf '\\033[?1049h\\033[?1000h\\033[?2004h'\n\
         echo ready >> \"$2\"\nwhile :; do sleep 0.1; done",
    );
    let second = rig.cli(
        "cli2",
        "stty -a | sed 's/-*pendin//' > \"$1.after\"\necho ready2 >> \"$2\"\nexit 0",
    );
    let args = |cli: String| -> Vec<String> {
        vec![
            cli,
            tty.to_string_lossy().into(),
            log.to_string_lossy().into(),
        ]
    };
    rig.core.queue(launch("r1", 1, args(first), base_env()));
    rig.core.queue(launch("r2", 2, args(second), base_env()));
    let mut yard = rig.run("s1");
    wait_until("the first CLI", 20, || read_file(&log).contains("ready\n"));
    rig.core.push("restart");
    wait_until("the second CLI", 20, || read_file(&log).contains("ready2"));
    assert_eq!(yard.wait(20).code(), Some(0));
    assert_eq!(
        read_file(&PathBuf::from(format!("{}.after", tty.display()))),
        read_file(&PathBuf::from(format!("{}.initial", tty.display()))),
        "the terminal modes are the ones from before the first CLI"
    );
    let shown = yard.pty.text();
    assert!(shown.contains("\x1b[?1049l"), "left the alternate screen");
    assert!(shown.contains("\x1b[?1000l"), "mouse reporting off");
    assert!(shown.contains("\x1b[?2004l"), "bracketed paste off");
    let causes: Vec<Value> = rig
        .core
        .requests("runs.exited")
        .iter()
        .map(|r| r["cause"].clone())
        .collect();
    assert_eq!(causes, [json!("restart"), json!("exited")]);
    assert_eq!(rig.core.requests("runs.claim").len(), 2);
}

/// The first CLI ended by itself, or was restarted already, when Core's word arrived.
#[test]
fn a_restart_meant_for_the_run_before_does_not_restart_this_one() {
    let rig = Rig::new();
    let log = rig.p("log.txt");
    let body = "echo ready >> \"$1\"\nwhile :; do sleep 0.1; done";
    let args = vec![rig.cli("cli", body), log.to_string_lossy().into()];
    rig.core.queue(launch("r1", 1, args.clone(), base_env()));
    rig.core.queue(launch("r2", 2, args, base_env()));
    let mut yard = rig.run("s1");
    let starts = |n: usize| read_file(&log).matches("ready\n").count() == n;
    wait_until("the first CLI", 20, || starts(1));
    rig.core.push_with("restart", json!({"generation": 1}));
    wait_until("the second CLI", 20, || starts(2));
    rig.core.push_with("restart", json!({"generation": 1}));
    std::thread::sleep(Duration::from_millis(1500));
    assert!(
        yard.child.try_wait().unwrap().is_none(),
        "{}",
        yard.pty.text()
    );
    assert_eq!(rig.core.requests("runs.claim").len(), 2);
    // One that is meant for it still counts.
    rig.core.push_with("restart", json!({"generation": 2}));
    rig.core.wait_request("runs.claim", 3);
    yard.wait(20);
}

#[test]
fn core_going_away_keeps_child_and_adopts_again() {
    let mut rig = Rig::new();
    let log = rig.p("log.txt");
    let cli = rig.cli(
        "cli",
        "echo ready >> \"$1\"\nwhile :; do echo beat >> \"$1\"; sleep 0.2; done",
    );
    rig.core.queue(launch(
        "r1",
        7,
        vec![cli, log.to_string_lossy().into()],
        base_env(),
    ));
    let mut yard = rig.run("s1");
    let started = rig.core.wait_request("runs.started", 1);
    let pid = started["pid"].as_i64().unwrap() as i32;
    let state = rig.core.state.clone();
    rig.core.stop();
    let before = read_file(&log).len();
    std::thread::sleep(Duration::from_millis(1500));
    assert!(alive(pid), "the CLI keeps running without Core");
    assert!(read_file(&log).len() > before, "and keeps working");
    rig.core = FakeCore::start(&rig.p("c.sock"), state);
    let adopt = rig.core.wait_request("runs.adopt", 1);
    assert_eq!(adopt["session_id"], "s1");
    assert_eq!(adopt["run_id"], "r1");
    assert_eq!(adopt["generation"], 7);
    assert_eq!(adopt["pid"], started["pid"]);
    assert_eq!(adopt["pgid"], started["pgid"]);
    assert_eq!(adopt["process_start_time"], started["process_start_time"]);
    rig.core.push("stop");
    rig.core.wait_request("runs.exited", 1);
    yard.wait(20);
    assert!(!alive(pid));
}

#[test]
fn nothing_secret_in_argv_or_stderr() {
    let rig = Rig::new();
    let log = rig.p("log.txt");
    let secret = "tok-9f8e7d6c5b4a-never-shown";
    let cli = rig.cli("cli", "echo ready >> \"$1\"\nwhile :; do sleep 0.1; done");
    rig.core.queue(launch(
        "r1",
        1,
        vec![cli, log.to_string_lossy().into()],
        json!({"PATH": "/usr/bin:/bin", "API_TOKEN": secret}),
    ));
    rig.core.queue(launch(
        "r2",
        2,
        vec!["/nonexistent/agent".into(), "prompt".into()],
        json!({"API_TOKEN": secret}),
    ));
    let mut yard = rig.run("s1");
    wait_until("the CLI", 20, || read_file(&log).contains("ready"));
    let ps = |args: &[&str]| {
        let out = Command::new("ps").args(args).output().unwrap();
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    let (ypid, cpid) = (
        yard.pid().to_string(),
        started_pid(&rig.core, 1).to_string(),
    );
    for pid in [&ypid, &cpid] {
        assert!(
            !ps(&["-o", "args=", "-p", pid]).contains(secret),
            "argv of {pid}"
        );
    }
    assert!(
        !arguments_and_environment(yard.pid()).contains(secret),
        "yard run must not put the launch into its own environment"
    );
    // This test process (cargo gave it CARGO_PKG_NAME) is not a system binary, whose environment
    // macOS hides, so it shows that the probe above is not blind.
    assert!(
        arguments_and_environment(std::process::id() as i32).contains("CARGO_PKG_NAME=yard"),
        "the check can see an environment at all"
    );
    // the second launch cannot start: its error must not carry the environment either
    rig.core.push("restart");
    wait_until("the failed start", 20, || {
        yard.pty.text().contains("could not start")
    });
    yard.wait(20);
    let shown = yard.pty.text();
    assert!(!shown.contains(secret), "{shown}");
    assert!(
        !shown.contains("prompt"),
        "the prompt is not echoed: {shown}"
    );
    let sent: String = rig
        .core
        .state
        .requests
        .lock()
        .unwrap()
        .iter()
        .map(|(_, r)| r.to_string())
        .collect();
    assert!(
        !sent.contains(secret),
        "nothing secret is sent back to Core"
    );
}

#[test]
fn ssh_kind_255_waits_for_host_and_claims_again() {
    let rig = Rig::new();
    let lost = rig.cli("ssh-lost", "exit 255");
    let fine = rig.cli("ssh-fine", "echo connected-again\nexit 0");
    let ssh = |run: &str, gen: u64, program: String| {
        json!({"run_id": run, "generation": gen, "kind": "ssh",
               "argv": [program, "-tt", "--", "user@box", "yard run --host s1"]})
    };
    rig.core.queue(ssh("r1", 1, lost));
    let mut yard = rig.run("s1");
    let exited = rig.core.wait_request("runs.exited", 1);
    assert_eq!(exited["cause"], "connection");
    wait_until("the notice", 20, || {
        yard.pty
            .text()
            .contains("Connection to user@box lost. Reconnecting.")
    });
    wait_until("another claim", 20, || {
        rig.core.requests("runs.claim").len() >= 3
    });
    assert!(
        yard.child.try_wait().unwrap().is_none(),
        "waits, does not give up"
    );
    rig.core.queue(ssh("r2", 2, fine));
    assert_eq!(yard.wait(30).code(), Some(0));
    assert!(yard.pty.text().contains("connected-again"));
    assert_eq!(rig.core.requests("runs.exited")[1]["cause"], "exited");
}

#[test]
fn an_ssh_that_was_killed_is_a_lost_connection() {
    let rig = Rig::new();
    let killed = rig.cli("ssh-killed", "kill -KILL $$");
    rig.core
        .queue(json!({"run_id": "r1", "generation": 1, "kind": "ssh",
        "argv": [killed, "-tt", "--", "user@box", "yard run --host s1"]}));
    let _yard = rig.run("s1");
    let exited = rig.core.wait_request("runs.exited", 1);
    assert_eq!(exited["cause"], "connection", "{exited}");
    wait_until("another claim", 20, || {
        rig.core.requests("runs.claim").len() >= 2
    });
}

/// A `yard run` that lost its ssh and waits for the host must still obey the terminal and the
/// system: SIGTERM and SIGHUP end it, with no CLI left and nothing claimed afterwards.
fn waiting_for_the_host(rig: &Rig) -> Yard {
    let lost = rig.cli("ssh-lost", "exit 255");
    rig.core
        .queue(json!({"run_id": "r1", "generation": 1, "kind": "ssh",
        "argv": [lost, "-tt", "--", "user@box", "yard run --host s1"]}));
    let yard = rig.run("s1");
    wait_until("another claim", 20, || {
        rig.core.requests("runs.claim").len() >= 2
    });
    yard
}

#[test]
fn sigterm_ends_a_yard_that_waits_for_the_host() {
    let rig = Rig::new();
    let mut yard = waiting_for_the_host(&rig);
    // SAFETY: signalling the child this test started.
    unsafe { libc::kill(yard.pid(), libc::SIGTERM) };
    let status = yard.wait(10);
    assert!(status.code().is_some() || status.signal().is_some());
    let claims = rig.core.requests("runs.claim").len();
    std::thread::sleep(Duration::from_secs(3));
    assert_eq!(
        rig.core.requests("runs.claim").len(),
        claims,
        "no claim after it ended"
    );
}

#[test]
fn sighup_ends_a_yard_that_waits_for_the_host() {
    let rig = Rig::new();
    let mut yard = waiting_for_the_host(&rig);
    // SAFETY: signalling the child this test started.
    unsafe { libc::kill(yard.pid(), libc::SIGHUP) };
    let status = yard.wait(10);
    assert!(status.code().is_some() || status.signal().is_some());
}

#[test]
fn attach_moves_the_agent_to_this_terminal() {
    let rig = Rig::new();
    let cli = rig.cli("cli", "exit 0");
    rig.core.queue(launch("r1", 1, vec![cli], base_env()));
    let mut yard = spawn_yard(&rig.core.path, &["attach", "s9"], &app_env(rig.dir.path()));
    assert_eq!(yard.wait(20).code(), Some(0));
    let claim = rig.core.requests("runs.claim")[0].clone();
    assert_eq!(claim["session_id"], "s9");
    assert_eq!(claim["take_over"], true);
    assert!(rig.core.requests("sessions.attach_command").is_empty());
}

/// On a host `yard run --host` never talks to Core, so it must start where no Core socket can be
/// found: no `--socket`, no `SWITCHYARD_SOCKET`, no `XDG_RUNTIME_DIR` (a plain ssh login).
#[test]
fn run_on_a_host_starts_without_any_core_socket() {
    let rig = Rig::new();
    let cli = rig.cli("cli", "exit 0");
    let runner_dir = rig.p("runner");
    std::fs::create_dir(&runner_dir).unwrap();
    let host_core = FakeCore::start(&runner_dir.join("run.sock"), Arc::new(CoreState::default()));
    host_core.queue(launch("r1", 1, vec![cli], base_env()));
    let mut env = app_env(rig.dir.path());
    env.push((
        "SWITCHYARD_RUNNER_DIR".into(),
        runner_dir.to_string_lossy().into(),
    ));
    let mut yard = spawn_yard_with(None, &["run", "--host", "s1"], &env);
    assert_eq!(yard.wait(20).code(), Some(0), "{}", yard.pty.text());
    assert_eq!(host_core.requests("runs.claim").len(), 1);
}

#[test]
fn run_on_a_host_claims_on_the_runner_socket() {
    let rig = Rig::new();
    let cli = rig.cli("cli", "exit 0");
    let runner_dir = rig.p("runner");
    std::fs::create_dir(&runner_dir).unwrap();
    let host_core = FakeCore::start(&runner_dir.join("run.sock"), Arc::new(CoreState::default()));
    host_core.queue(launch("r1", 1, vec![cli], base_env()));
    let mut env = app_env(rig.dir.path());
    env.push((
        "SWITCHYARD_RUNNER_DIR".into(),
        runner_dir.to_string_lossy().into(),
    ));
    let mut yard = spawn_yard(&rig.core.path, &["run", "--host", "s1"], &env);
    assert_eq!(yard.wait(20).code(), Some(0));
    assert_eq!(host_core.requests("runs.claim").len(), 1);
    assert!(rig.core.requests("runs.claim").is_empty());
}

#[test]
fn the_client_id_option_is_sent_with_the_claim_and_wins_over_the_environment() {
    let rig = Rig::new();
    let cli = rig.cli("cli", "exit 0");
    rig.core.queue(launch("r1", 1, vec![cli], base_env()));
    let mut env = app_env(rig.dir.path());
    env.push(("SWITCHYARD_CLIENT_ID".into(), "from-env".into()));
    let args = ["run", "s1", "--client-id", "window-1"];
    let mut yard = spawn_yard(&rig.core.path, &args, &env);
    assert_eq!(yard.wait(20).code(), Some(0));
    assert_eq!(rig.core.requests("runs.claim")[0]["client_id"], "window-1");
}

/// Bringing an agent back can take Core longer than the other calls: a host is asked first.
#[test]
fn a_claim_that_takes_long_is_waited_for_and_the_terminal_says_so() {
    let rig = Rig::new();
    let cli = rig.cli("cli", "echo the agent is here");
    rig.core
        .queue(launch("r1", 1, vec![cli], json!({"PATH": "/usr/bin:/bin"})));
    rig.core.answers_late("runs.claim", 12);
    let mut yard = rig.run("s1");
    wait_until("the terminal says that it waits", 8, || {
        yard.pty.text().contains("Still waiting for Switchyard")
    });
    assert_eq!(yard.wait(20).code(), Some(0));
    wait_until("the agent ran", 5, || {
        yard.pty.text().contains("the agent is here")
    });
    assert_eq!(rig.core.requests("runs.claim").len(), 1);
    assert_eq!(yard.pty.text().matches("Still waiting").count(), 1);
}

#[test]
fn a_claim_that_is_answered_at_once_says_nothing_about_waiting() {
    let rig = Rig::new();
    let cli = rig.cli("cli", "sleep 5");
    rig.core
        .queue(launch("r1", 1, vec![cli], json!({"PATH": "/usr/bin:/bin"})));
    let mut yard = rig.run("s1");
    assert_eq!(yard.wait(20).code(), Some(0));
    assert!(!yard.pty.text().contains("waiting"), "{}", yard.pty.text());
}

#[test]
fn a_yard_that_waits_for_its_claim_ends_with_its_terminal() {
    let rig = Rig::new();
    rig.core.answers_late("runs.claim", 30);
    let mut yard = rig.run("s1");
    rig.core.wait_request("runs.claim", 1);
    yard.pty.hangup();
    assert_eq!(yard.wait(3).code(), Some(129));
}

#[test]
fn a_yard_that_waits_for_its_claim_ends_when_told_to() {
    let rig = Rig::new();
    rig.core.answers_late("runs.claim", 30);
    let mut yard = rig.run("s1");
    rig.core.wait_request("runs.claim", 1);
    // SAFETY: signalling the child of this test.
    unsafe { libc::kill(yard.pid(), libc::SIGTERM) };
    assert_eq!(yard.wait(3).code(), Some(143));
}

/// Only the claim may take long: a Core that is silent otherwise must not hold the agent's end.
#[test]
fn the_other_calls_keep_their_limit() {
    let rig = Rig::new();
    let cli = rig.cli("cli", "exit 0");
    rig.core
        .queue(launch("r1", 1, vec![cli], json!({"PATH": "/usr/bin:/bin"})));
    rig.core.answers_late("runs.started", 40);
    let began = Instant::now();
    let mut yard = rig.run("s1");
    yard.wait(30);
    assert!(began.elapsed() < Duration::from_secs(28));
}
