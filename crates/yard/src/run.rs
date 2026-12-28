//! `yard run <session>`: starts an agent's CLI on this terminal and stays its parent.
//!
//! Core builds the launch (docs/direct-terminal.md, section 2); this process only executes it.
//! The environment of a launch holds secrets: it goes from the socket into `execve` and nowhere
//! else. It is never written to a log, to the terminal, to an error text or to our own process
//! environment, and `Launch`'s `Debug` shows names only.

use crate::client::CallError;
use crate::commands::{Ctx, Failure};
use crate::opencode;
use crate::proc::{self, Pid, Tracker};
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};
use switchyard_proto::{
    error_code, method, ExitCause, Launch, LaunchKind, MessageFate, RpcError, RunExit, StopPlan,
};

/// Looked at every this often while a CLI runs.
const TICK: Duration = Duration::from_millis(25);
/// What is below this process is recorded this often. More often where there is no subreaper: what
/// left its parent between two looks is not found there.
const TRACK_EVERY: Duration =
    Duration::from_millis(if cfg!(target_os = "linux") { 2000 } else { 500 });
const CALL_TIMEOUT: Duration = Duration::from_secs(10);
/// Before Core answers a claim it may stop another run, build the launch and hand it to a host.
const CLAIM_TIMEOUT: Duration = Duration::from_secs(45);
/// A claim that takes longer than this is explained in the terminal.
const SAY_WAITING_AFTER: Duration = Duration::from_secs(3);
const LOOK_WHILE_WAITING: Duration = Duration::from_millis(100);
const MAX_LINE: u64 = 32 << 20;
/// Longest wait for the next claim after an ssh connection ended.
const CLAIM_RETRY_MAX: Duration = Duration::from_secs(10);

/// What `ssh` ends with when its connection is lost, and what `yard run --host` ends with when the
/// CLI did not end by itself: for the terminal at the other end both mean "claim it again".
const NOT_BY_ITSELF: i32 = 255;

static HANGUP: AtomicBool = AtomicBool::new(false);
static TERMINATE: AtomicBool = AtomicBool::new(false);

extern "C" fn on_hangup(_: libc::c_int) {
    HANGUP.store(true, Ordering::SeqCst);
}

extern "C" fn on_terminate(_: libc::c_int) {
    TERMINATE.store(true, Ordering::SeqCst);
}

fn handle(sig: libc::c_int, handler: usize) {
    // SAFETY: a zeroed sigaction with a handler that only stores to an atomic; no SA_RESTART,
    // so waits are interrupted and the loop looks at the flags.
    unsafe {
        let mut act: libc::sigaction = std::mem::zeroed();
        act.sa_sigaction = handler;
        libc::sigemptyset(&mut act.sa_mask);
        libc::sigaction(sig, &act, std::ptr::null_mut());
    }
}

fn install_signals() {
    handle(libc::SIGHUP, on_hangup as *const () as usize);
    handle(libc::SIGTERM, on_terminate as *const () as usize);
    // This process is in the background group while the CLI owns the terminal; it must still be
    // able to restore the terminal. The CLI gets these back to their default (see spawn_on_tty).
    for sig in [libc::SIGTTOU, libc::SIGTTIN, libc::SIGTSTP] {
        handle(sig, libc::SIG_IGN);
    }
}

// ------------------------------------------------------------------ terminal

struct SavedTerminal {
    modes: libc::termios,
}

impl SavedTerminal {
    fn save() -> Option<Self> {
        // SAFETY: tcgetattr fills a termios for descriptor 0.
        let mut modes: libc::termios = unsafe { std::mem::zeroed() };
        (unsafe { libc::tcgetattr(0, &mut modes) } == 0).then_some(Self { modes })
    }

    /// Takes the terminal back: modes as they were, and the screen as a shell would expect it.
    fn restore(&self) {
        // SAFETY: plain tty calls on descriptor 0 with SIGTTOU ignored.
        unsafe {
            libc::tcsetpgrp(0, libc::getpgrp());
            libc::tcsetattr(0, libc::TCSANOW, &self.modes);
        }
        reset_screen();
    }
}

/// Undoes what a full-screen program leaves on: alternate screen, mouse and focus reporting,
/// bracketed paste, keyboard protocol, application keys, hidden cursor, colours.
fn reset_screen() {
    // SAFETY: isatty on descriptor 1.
    if unsafe { libc::isatty(1) } != 1 {
        return;
    }
    let seq = "\x1b[<99u\x1b[?1049l\x1b[?1000l\x1b[?1002l\x1b[?1003l\x1b[?1004l\x1b[?1006l\
               \x1b[?2004l\x1b[?1l\x1b>\x1b[?25h\x1b[0m";
    // SAFETY: writing a valid buffer; errors (a hung-up terminal) are of no use.
    unsafe { libc::write(1, seq.as_ptr().cast(), seq.len()) };
}

fn say(line: &str) {
    // SAFETY: as above.
    unsafe {
        libc::write(1, line.as_ptr().cast(), line.len());
        libc::write(1, b"\r\n".as_ptr().cast(), 2);
    }
}

/// The terminal went away: the kernel reports it as a hangup or as errors on the descriptor.
fn terminal_hung_up() -> bool {
    let mut p = libc::pollfd {
        fd: 0,
        events: 0,
        revents: 0,
    };
    // SAFETY: one valid pollfd, no waiting.
    let n = unsafe { libc::poll(&mut p, 1, 0) };
    if n > 0 && p.revents & (libc::POLLHUP | libc::POLLERR | libc::POLLNVAL) != 0 {
        return true;
    }
    // SAFETY: tcgetpgrp on descriptor 0.
    let fg = unsafe { libc::tcgetpgrp(0) };
    fg < 0 && std::io::Error::last_os_error().raw_os_error() != Some(libc::EINTR)
}

const TERMINAL_VARS: &[&str] = &[
    "TERM",
    "COLORTERM",
    "TERM_PROGRAM",
    "TERM_PROGRAM_VERSION",
    "TERMINFO",
    "LANG",
    "VTE_VERSION",
    "KONSOLE_VERSION",
    "COLORFGBG",
];

/// The variables that describe this terminal, from our own environment: the CLI must see the
/// terminal a shell in this window would see, whatever the launch says.
pub fn terminal_env() -> Vec<(String, String)> {
    std::env::vars_os()
        .filter_map(|(k, v)| Some((k.into_string().ok()?, v.into_string().ok()?)))
        .filter(|(k, _)| {
            TERMINAL_VARS.contains(&k.as_str())
                || k.starts_with("LC_")
                // Not about the terminal, but the owner's word on it goes over Switchyard's.
                || k == switchyard_proto::CLAUDE_STEP_LISTS_VARIABLE
        })
        .collect()
}

// ------------------------------------------------------------------ spawning and stopping

/// Starts the launch as a child on this terminal: its own process group, the terminal's
/// foreground group, default signal handling. Its environment is the one of this terminal with
/// what the launch says, which is what the owner's shell would add and what Switchyard does.
pub fn spawn_on_tty(launch: &Launch, terminal_env: &[(String, String)]) -> std::io::Result<Child> {
    let Some((program, args)) = launch.argv.split_first() else {
        return Err(std::io::Error::other("the launch has no program"));
    };
    let mut cmd = Command::new(program);
    cmd.args(args);
    cmd.envs(&launch.env);
    cmd.envs(terminal_env.iter().map(|(k, v)| (k, v)));
    if !launch.cwd.is_empty() {
        cmd.current_dir(&launch.cwd);
    }
    cmd.process_group(0);
    switchyard_proto::process::close_inherited_fds(&mut cmd);
    // SAFETY: only async-signal-safe calls: signal, tcsetpgrp, getpid, sigprocmask, prctl.
    unsafe {
        cmd.pre_exec(|| {
            // Take the terminal: from a background group that needs SIGTTOU out of the way.
            libc::signal(libc::SIGTTOU, libc::SIG_IGN);
            libc::tcsetpgrp(0, libc::getpid());
            for sig in [
                libc::SIGTTOU,
                libc::SIGTTIN,
                libc::SIGTSTP,
                libc::SIGHUP,
                libc::SIGTERM,
                libc::SIGINT,
                libc::SIGPIPE,
            ] {
                libc::signal(sig, libc::SIG_DFL);
            }
            let mut none: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut none);
            libc::sigprocmask(libc::SIG_SETMASK, &none, std::ptr::null_mut());
            #[cfg(target_os = "linux")]
            libc::prctl(
                libc::PR_SET_PDEATHSIG,
                libc::SIGTERM as libc::c_ulong,
                0,
                0,
                0,
            );
            Ok(())
        });
    }
    cmd.spawn()
}

/// `(exit code, signal)` of a finished child.
type Status = (Option<i32>, Option<i32>);

/// Collects the child if it has ended. A stopped child (Ctrl-Z, no shell to resume it) goes on.
fn poll_child(pid: Pid) -> Option<Status> {
    let mut raw = 0;
    // SAFETY: waitpid with a valid out pointer.
    let r = unsafe { libc::waitpid(pid, &mut raw, libc::WNOHANG | libc::WUNTRACED) };
    if r == 0 {
        return None;
    }
    if r < 0 {
        // Not ours any more (already collected): it is gone.
        return Some((None, None));
    }
    if libc::WIFSTOPPED(raw) {
        // SAFETY: continuing our own child's group.
        unsafe { libc::kill(-pid, libc::SIGCONT) };
        return None;
    }
    if libc::WIFSIGNALED(raw) {
        return Some((None, Some(libc::WTERMSIG(raw))));
    }
    Some((Some(libc::WEXITSTATUS(raw)), None))
}

fn wait_for_child(pid: Pid, limit: Duration, tracker: &mut dyn Tracker) -> Option<Status> {
    let end = Instant::now() + limit;
    let mut next_look = Instant::now();
    loop {
        if let Some(s) = poll_child(pid) {
            return Some(s);
        }
        if Instant::now() >= end {
            return None;
        }
        if Instant::now() >= next_look {
            tracker.refresh();
            next_look = Instant::now() + Duration::from_millis(250);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn kill(pid: Pid, sig: i32) {
    // SAFETY: plain kill(2); callers pass our own child or a process just verified by the tracker.
    unsafe { libc::kill(pid, sig) };
}

/// Ends what the CLI left behind: SIGTERM, wait, SIGKILL for the rest.
pub fn clean_leftovers(plan: &StopPlan, tracker: &mut dyn Tracker) {
    tracker.refresh();
    let first = tracker.survivors();
    if first.is_empty() {
        return;
    }
    tracker.signal(libc::SIGTERM);
    let end = Instant::now() + Duration::from_millis(plan.kill_wait_ms);
    while Instant::now() < end && !tracker.survivors().is_empty() {
        std::thread::sleep(Duration::from_millis(20));
    }
    tracker.signal(libc::SIGKILL);
    // Give the kernel a moment so that the caller sees them gone.
    let settle = Instant::now() + Duration::from_millis(500);
    while Instant::now() < settle && !tracker.survivors().is_empty() {
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Stops the CLI the way section 5 of the design says, then what it left behind. SIGTERM first so
/// that it can save the conversation; SIGKILL only after the limit.
pub fn stop_tree(
    child: &mut Child,
    plan: &StopPlan,
    tracker: &mut dyn Tracker,
    // What ends after the CLI and before what it left behind.
    then: impl FnOnce(),
) -> RunExit {
    let pid = child.id() as Pid;
    tracker.refresh();
    let mut status = poll_child(pid);
    if status.is_none() {
        kill(pid, libc::SIGTERM);
        status = wait_for_child(pid, Duration::from_millis(plan.term_wait_ms), tracker);
    }
    if status.is_none() {
        // The child is still ours (not collected), so its process group id is still its own.
        kill(-pid, libc::SIGKILL);
        kill(pid, libc::SIGKILL);
        status = wait_for_child(pid, Duration::from_secs(5), tracker);
    }
    // What `then` ends leaves children that no parent leads to: they are recorded before.
    tracker.refresh();
    then();
    clean_leftovers(plan, tracker);
    let (exit_code, signal) = status.unwrap_or((None, None));
    RunExit {
        exit_code,
        signal,
        cause: ExitCause::Stopped,
        next_message: None,
    }
}

// ------------------------------------------------------------------ the connection to Core

enum Inbound {
    Response(u64, Result<Value, RpcError>),
    /// The method, and for `restart` the generation of the run it is meant for.
    Notice(String, Option<u64>),
    Closed,
}

/// A connection that stays open: answers to our requests and what Core pushes (`restart`, `stop`).
struct Link {
    stream: UnixStream,
    rx: Receiver<Inbound>,
    next_id: u64,
    notices: VecDeque<(String, Option<u64>)>,
    closed: bool,
}

impl Link {
    fn connect(socket: &Path) -> std::io::Result<Link> {
        let stream = UnixStream::connect(socket)?;
        let reader_stream = stream.try_clone()?;
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut reader = BufReader::new(reader_stream);
            loop {
                let mut line = Vec::new();
                match reader.by_ref().take(MAX_LINE).read_until(b'\n', &mut line) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {}
                }
                let Ok(value) = serde_json::from_slice::<Value>(&line) else {
                    continue;
                };
                let message = if let Some(m) = value.get("method").and_then(Value::as_str) {
                    let meant_for = value["params"]["generation"].as_u64();
                    Inbound::Notice(m.to_string(), meant_for)
                } else if let Some(id) = value.get("id").and_then(Value::as_u64) {
                    let answer = match value.get("error") {
                        Some(e) => Err(serde_json::from_value(e.clone()).unwrap_or(RpcError {
                            code: error_code::INTERNAL,
                            message: "malformed error".into(),
                            data: None,
                        })),
                        None => Ok(value.get("result").cloned().unwrap_or(Value::Null)),
                    };
                    Inbound::Response(id, answer)
                } else {
                    continue;
                };
                if tx.send(message).is_err() {
                    return;
                }
            }
            let _ = tx.send(Inbound::Closed);
        });
        Ok(Link {
            stream,
            rx,
            next_id: 1,
            notices: VecDeque::new(),
            closed: false,
        })
    }

    /// Moves what has arrived into `notices`; true while the connection is open.
    fn pump(&mut self) -> bool {
        while let Ok(message) = self.rx.try_recv() {
            match message {
                Inbound::Notice(m, of) => self.notices.push_back((m, of)),
                Inbound::Closed => self.closed = true,
                Inbound::Response(..) => {}
            }
        }
        !self.closed
    }

    /// The next word of Core that ends the run of `generation`, if one has arrived.
    fn told_to_end(&mut self, generation: u64) -> Option<ExitCause> {
        while let Some((notice, meant_for)) = self.notices.pop_front() {
            match notice.as_str() {
                // One that was still on its way when the run it was for had ended.
                m if m == method::RUN_RESTART && meant_for.is_some_and(|g| g != generation) => {}
                m if m == method::RUN_RESTART => return Some(ExitCause::Restart),
                m if m == method::RUN_STOP => return Some(ExitCause::Stopped),
                _ => {}
            }
        }
        None
    }

    fn call(&mut self, method: &str, params: Value) -> Result<Value, CallError> {
        self.call_within(CALL_TIMEOUT, method, params, |_| true)
    }

    /// `keep_waiting` is asked again and again, with the time waited so far, until the answer is here.
    fn call_within(
        &mut self,
        limit: Duration,
        method: &str,
        params: Value,
        mut keep_waiting: impl FnMut(Duration) -> bool,
    ) -> Result<Value, CallError> {
        let id = self.next_id;
        self.next_id += 1;
        let request = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        self.stream
            .set_write_timeout(Some(CALL_TIMEOUT))
            .map_err(|e| CallError::Unreachable(e.to_string()))?;
        let mut writer = &self.stream;
        writer
            .write_all(format!("{request}\n").as_bytes())
            .map_err(|e| {
                self.closed = true;
                CallError::Unreachable(e.to_string())
            })?;
        let began = Instant::now();
        loop {
            let left = limit.saturating_sub(began.elapsed());
            match self.rx.recv_timeout(left.min(LOOK_WHILE_WAITING)) {
                Ok(Inbound::Response(got, answer)) if got == id => {
                    return answer.map_err(CallError::Rpc);
                }
                Ok(Inbound::Response(..)) => {}
                Ok(Inbound::Notice(m, of)) => self.notices.push_back((m, of)),
                Ok(Inbound::Closed) | Err(RecvTimeoutError::Disconnected) => {
                    self.closed = true;
                    return Err(CallError::Unreachable("connection closed".into()));
                }
                Err(RecvTimeoutError::Timeout) if began.elapsed() >= limit => {
                    return Err(CallError::Timeout);
                }
                Err(RecvTimeoutError::Timeout) if !keep_waiting(began.elapsed()) => {
                    return Err(CallError::Stopped);
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
    }
}

fn run_socket_on_host() -> PathBuf {
    std::env::var_os("SWITCHYARD_RUNNER_DIR")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("XDG_RUNTIME_DIR").map(|d| PathBuf::from(d).join("switchyard-runner"))
        })
        .or_else(|| {
            std::env::var_os("HOME")
                .map(|h| PathBuf::from(h).join(".local/state/switchyard-runner"))
        })
        .unwrap_or_else(|| PathBuf::from("/tmp"))
        .join("run.sock")
}

/// Never echoes what Core sent: a parse error of serde can quote the value.
fn parse_launch(value: Value) -> Result<Launch, CallError> {
    let invalid = || CallError::Protocol("Core sent a launch that cannot be used".into());
    let launch: Launch = serde_json::from_value(value).map_err(|_| invalid())?;
    let nul = |s: &String| s.contains('\0');
    if launch.argv.is_empty()
        || launch.argv[0].is_empty()
        || launch.argv.iter().any(nul)
        || launch
            .env
            .iter()
            .any(|(k, v)| k.is_empty() || k.contains('=') || nul(k) || nul(v))
        || nul(&launch.cwd)
    {
        return Err(invalid());
    }
    Ok(launch)
}

// ------------------------------------------------------------------ the run

struct Runner {
    socket: PathBuf,
    /// Core's socket for what an agent reports, as `yard hook event` would find it here.
    hook_socket: PathBuf,
    session: String,
    /// This is the end on a host, below its sshd.
    host_side: bool,
    client_id: Option<String>,
    terminal_env: Vec<(String, String)>,
    saved: Option<SavedTerminal>,
    link: Option<Link>,
}

enum Next {
    /// Claim and start the next launch at once (Core asked for a restart).
    Restart,
    /// An ssh connection ended: wait for the host and claim again.
    WaitForHost,
    /// Ended; this is the exit code of `yard run`.
    Done(i32),
}

/// The end of a run whose CLI was never started. Its message may have gone to the server all the
/// same.
fn not_started(message: Option<MessageFate>) -> RunExit {
    RunExit {
        exit_code: Some(127),
        signal: None,
        cause: ExitCause::Exited,
        next_message: message,
    }
}

fn exit_code_of(exit: &RunExit) -> i32 {
    exit.exit_code
        .unwrap_or_else(|| exit.signal.map_or(1, |s| 128 + s))
}

/// The exit code of `yard run --host`. It is all that the `yard run` at the other end of a healthy
/// ssh connection learns, so it must tell an end by itself from every other one.
fn host_exit_code(exit: &RunExit) -> i32 {
    match (exit.cause, exit_code_of(exit)) {
        // Core still hears the real code from the Runner.
        (ExitCause::Exited, NOT_BY_ITSELF) => 1,
        (ExitCause::Exited, code) => code,
        _ => NOT_BY_ITSELF,
    }
}

/// A claim on a host that may work later: the Runner restarts, its link to Core is down, the offer
/// ran out. No CLI was started, so the agent did not end.
fn host_claim_failed(e: CallError) -> Failure {
    let later = match &e {
        CallError::Unreachable(_) | CallError::Timeout => true,
        CallError::Rpc(e) => [error_code::CONFLICT, error_code::INTERNAL].contains(&e.code),
        _ => false,
    };
    let mut failure = Failure::from(e);
    if later {
        failure.code = NOT_BY_ITSELF;
    }
    failure
}

fn host_of(argv: &[String]) -> String {
    argv.iter()
        .position(|a| a == "--")
        .and_then(|i| argv.get(i + 1))
        .cloned()
        .unwrap_or_else(|| "the host".into())
}

fn stop_requested() -> Option<ExitCause> {
    if HANGUP.load(Ordering::SeqCst) {
        Some(ExitCause::TerminalClosed)
    } else if TERMINATE.load(Ordering::SeqCst) {
        Some(ExitCause::Stopped)
    } else {
        None
    }
}

/// The exit code of a `yard run` that ended before it had an agent.
fn stopped_while_waiting() -> i32 {
    match stop_requested() {
        Some(ExitCause::Stopped) => 128 + libc::SIGTERM,
        _ => 128 + libc::SIGHUP,
    }
}

fn now_micros() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_micros() as u64)
}

impl Runner {
    fn reconnect(&mut self) -> bool {
        match Link::connect(&self.socket) {
            Ok(l) => {
                self.link = Some(l);
                true
            }
            Err(_) => false,
        }
    }

    /// `Stopped` when the terminal closed or we were told to end before Core answered.
    fn claim(&mut self, take_over: bool) -> Result<Launch, CallError> {
        if self.link.as_mut().is_none_or(|l| !l.pump()) && !self.reconnect() {
            return Err(CallError::Unreachable("Core is not running".into()));
        }
        let mut params = json!({"session_id": self.session, "take_over": take_over});
        if let Some(id) = &self.client_id {
            params["client_id"] = json!(id);
        }
        let link = self.link.as_mut().expect("connected above");
        let mut said = false;
        let value = link.call_within(CLAIM_TIMEOUT, method::RUNS_CLAIM, params, |waited| {
            if stop_requested().is_some() || terminal_hung_up() {
                return false;
            }
            if waited >= SAY_WAITING_AFTER && !said {
                said = true;
                say("Still waiting for Switchyard to start this agent.");
            }
            true
        })?;
        parse_launch(value)
    }

    /// Claims the next launch, waiting (for an ssh host that is not connected yet) while Core has
    /// nothing to offer. `None` when the terminal closed or we were told to end while waiting.
    fn claim_waiting(&mut self) -> Result<Option<Launch>, Failure> {
        let mut pause = Duration::from_secs(1);
        loop {
            match self.claim(false) {
                Ok(l) => return Ok(Some(l)),
                Err(CallError::Stopped) => return Ok(None),
                Err(CallError::Rpc(e)) if e.code == error_code::CONFLICT => {}
                Err(CallError::Unreachable(_) | CallError::Timeout) => {}
                Err(e) => return Err(e.into()),
            }
            let end = Instant::now() + pause;
            while Instant::now() < end {
                if stop_requested().is_some() || terminal_hung_up() {
                    return Ok(None);
                }
                std::thread::sleep(TICK);
            }
            pause = (pause * 2).min(CLAIM_RETRY_MAX);
        }
    }

    /// Tells Core the run ended. Bounded: the terminal may be going away.
    fn report_exit(&mut self, run_id: &str, exit: &RunExit) {
        let mut params = json!({
            "session_id": self.session, "run_id": run_id,
            "exit_code": exit.exit_code, "signal": exit.signal, "cause": exit.cause,
        });
        if let Some(fate) = exit.next_message {
            params["next_message"] = json!(fate);
        }
        let end = Instant::now() + Duration::from_secs(4);
        loop {
            if self.link.as_mut().is_some_and(|l| l.pump()) {
                match self
                    .link
                    .as_mut()
                    .expect("checked")
                    .call(method::RUNS_EXITED, params.clone())
                {
                    Ok(_) | Err(CallError::Rpc(_)) => return,
                    Err(_) => {}
                }
            }
            self.link = None;
            if Instant::now() >= end {
                return;
            }
            if !self.reconnect() {
                std::thread::sleep(Duration::from_millis(200));
            }
        }
    }

    fn run_one(&mut self, launch: &Launch) -> Result<Next, Failure> {
        let program = launch.argv.first().cloned().unwrap_or_default();
        // A second program beside the CLI: it starts first, and ends after it.
        let mut server = None;
        let mut alone = None;
        let mut screen = None;
        let mut message = None;
        if let Some(helper) = &launch.helper {
            // Until the screen has the terminal, Ctrl-C reaches this process. It ends what was
            // started like SIGTERM: on a Mac nothing else ends the server.
            handle(libc::SIGINT, on_terminate as *const () as usize);
            // The start takes a while: what Core says meanwhile is heard during it.
            let mut told = None;
            let link = &mut self.link;
            let mut stop = || {
                if let Some(link) = link {
                    link.pump();
                    told = told.or_else(|| link.told_to_end(launch.generation));
                }
                told.is_some() || stop_requested().is_some() || terminal_hung_up()
            };
            let started = opencode::start(
                helper,
                launch,
                &self.terminal_env,
                &mut stop,
                &say,
                &mut message,
            );
            match started {
                opencode::Start::Joined(joined) => {
                    screen = Some(joined.screen(launch, &self.terminal_env));
                    server = Some(joined);
                }
                opencode::Start::Alone(without) => {
                    screen = Some(without.screen(launch));
                    alone = Some(without);
                }
                opencode::Start::Stopped => {
                    let asked = stop_requested();
                    let cause = asked.or(told).unwrap_or(ExitCause::TerminalClosed);
                    let exit = RunExit {
                        exit_code: None,
                        signal: None,
                        cause,
                        next_message: message,
                    };
                    self.report_exit(&launch.run_id, &exit);
                    return Ok(match cause {
                        ExitCause::Restart => Next::Restart,
                        _ if self.host_side => Next::Done(host_exit_code(&exit)),
                        ExitCause::Stopped => Next::Done(128 + libc::SIGTERM),
                        _ => Next::Done(128 + libc::SIGHUP),
                    });
                }
                opencode::Start::Refused(why) => {
                    self.report_exit(&launch.run_id, &not_started(message));
                    return Err(Failure::new(why));
                }
            }
        }
        let mut child = match spawn_on_tty(screen.as_ref().unwrap_or(launch), &self.terminal_env) {
            Ok(c) => c,
            Err(e) => {
                // Only the program and the system's reason: not the arguments (a prompt) and
                // not the environment.
                drop(server);
                self.report_exit(&launch.run_id, &not_started(message));
                return Err(Failure::new(format!("could not start {program}: {e}")));
            }
        };
        if launch.helper.is_some() {
            handle(libc::SIGINT, libc::SIG_DFL);
        }
        let pid = child.id() as Pid;
        let start = proc::start_time(pid).unwrap_or_else(now_micros);
        let mut tracker = proc::tracker_for(pid);
        tracker.refresh();
        let mut adopt_backoff = Duration::from_millis(200);
        let mut next_adopt = Instant::now();
        let mut next_track = Instant::now() + TRACK_EVERY;
        let started = json!({
            "run_id": launch.run_id, "pid": pid, "pgid": pid, "process_start_time": start,
        });
        let mut superseded = false;
        if let Some(link) = self.link.as_mut() {
            // Core refusing means another run took over: this one must not go on.
            if let Err(CallError::Rpc(_)) = link.call(method::RUNS_STARTED, started) {
                superseded = true;
            }
        }
        // Lives as long as this run: dropped, it says no more.
        let mut telling = None;
        // Only now: Core forgets at `runs.started` what an agent said before.
        if !superseded {
            let hook_socket = launch.env.get("SWITCHYARD_SOCKET").map(PathBuf::from);
            let core = opencode::Core::new(
                hook_socket.unwrap_or_else(|| self.hook_socket.clone()),
                self.session.clone(),
                launch.run_id.clone(),
            );
            if let Some(server) = &mut server {
                server.report(core);
            } else if let Some(alone) = &alone {
                telling = Some(alone.keep_telling(core));
            }
        }
        let mut server_died = false;
        let mut cause: Option<ExitCause> = superseded.then_some(ExitCause::Stopped);
        let mut restart = false;
        let natural = loop {
            if cause.is_none() {
                let status = poll_child(pid);
                // Looked at after the child: one that ended because its terminal closed (it reads
                // the end of its input, or gets the hangup too) did not end by itself.
                cause = stop_requested();
                if cause.is_none() && terminal_hung_up() {
                    cause = Some(ExitCause::TerminalClosed);
                }
                if status.is_some() {
                    break status;
                }
                // The screen does not end by itself when its server is gone. Every open
                // question is over first, then the screen is stopped like any other.
                if let Some(server) = &mut server {
                    if cause.is_none() && server.server_died() {
                        server.leave(true);
                        server_died = true;
                        cause = Some(ExitCause::Stopped);
                    }
                }
            }
            if cause.is_some() {
                break None;
            }
            let open = self.link.as_mut().map(Link::pump);
            match open {
                Some(true) => {
                    let link = self.link.as_mut().expect("open");
                    while let Some(told) = link.told_to_end(launch.generation) {
                        restart |= told == ExitCause::Restart;
                        cause = Some(told);
                    }
                }
                Some(false) => {
                    // Core went away: the CLI keeps running and we look for Core again.
                    self.link = None;
                    adopt_backoff = Duration::from_millis(200);
                    next_adopt = Instant::now();
                }
                None => {
                    if Instant::now() >= next_adopt {
                        if self.reconnect() {
                            let adopt = json!({
                                "session_id": self.session, "run_id": launch.run_id,
                                "generation": launch.generation, "pid": pid, "pgid": pid,
                                "process_start_time": start,
                            });
                            match self
                                .link
                                .as_mut()
                                .expect("just connected")
                                .call(method::RUNS_ADOPT, adopt)
                            {
                                Ok(_) => {
                                    if let Some(server) = &server {
                                        server.adopted();
                                    }
                                    if let Some(telling) = &telling {
                                        telling.adopted();
                                    }
                                }
                                Err(CallError::Rpc(_)) => cause = Some(ExitCause::Stopped),
                                Err(_) => self.link = None,
                            }
                        }
                        if self.link.is_none() {
                            next_adopt = Instant::now() + adopt_backoff;
                            adopt_backoff = (adopt_backoff * 2).min(Duration::from_secs(5));
                        }
                    }
                }
            }
            if cause.is_none() && Instant::now() >= next_track {
                tracker.refresh();
                next_track = Instant::now() + TRACK_EVERY;
            }
            if cause.is_none() {
                std::thread::sleep(TICK);
            }
        };

        let mut exit = match natural {
            Some((exit_code, signal)) => {
                // The CLI ended by itself; what it started may still run.
                if let Some(server) = &mut server {
                    // While the server lives, what it started apart is still below it.
                    tracker.refresh();
                    server.stop();
                }
                clean_leftovers(&launch.stop, tracker.as_mut());
                // ssh killed by a signal says nothing about the agent either.
                let ssh_lost = launch.kind == LaunchKind::Ssh
                    && (exit_code == Some(NOT_BY_ITSELF) || signal.is_some());
                let by_itself = if ssh_lost {
                    ExitCause::Connection
                } else {
                    ExitCause::Exited
                };
                RunExit {
                    exit_code,
                    signal,
                    cause: cause.unwrap_or(by_itself),
                    next_message: None,
                }
            }
            None => {
                if let Some(server) = &mut server {
                    server.begin_stop();
                }
                let then = || {
                    if let Some(server) = &mut server {
                        server.stop();
                    }
                };
                let mut exit = stop_tree(&mut child, &launch.stop, tracker.as_mut(), then);
                exit.cause = cause.unwrap_or(ExitCause::Stopped);
                exit
            }
        };
        drop(telling);
        if let Some(saved) = &self.saved {
            saved.restore();
        }
        if let Some(server) = server.as_ref().filter(|_| server_died) {
            say("OpenCode's server ended, so the agent was stopped.");
            for line in server.last_words().lines() {
                say(line);
            }
        }
        exit.next_message = message;
        self.report_exit(&launch.run_id, &exit);
        Ok(match exit.cause {
            _ if restart => Next::Restart,
            ExitCause::Connection => {
                say(&format!(
                    "Connection to {} lost. Reconnecting.",
                    host_of(&launch.argv)
                ));
                Next::WaitForHost
            }
            _ if self.host_side => Next::Done(host_exit_code(&exit)),
            _ => Next::Done(exit_code_of(&exit)),
        })
    }
}

/// Runs the session's agent on this terminal until it ends. The return value is the exit code of
/// `yard run`: the CLI's own, or 128 plus the signal.
pub fn run(
    ctx: &Ctx,
    session: &str,
    take_over: bool,
    host_side: bool,
    client_id: Option<String>,
) -> Result<i32, Failure> {
    // SAFETY: isatty on descriptor 0.
    if unsafe { libc::isatty(0) } != 1 {
        return Err(Failure::new(
            "yard run needs a terminal: Switchyard's terminals start it, or run `yard attach` in one",
        ));
    }
    install_signals();
    proc::become_subreaper();
    let socket = if host_side {
        run_socket_on_host()
    } else {
        ctx.socket.clone()
    };
    let mut runner = Runner {
        socket,
        hook_socket: ctx.socket.clone(),
        session: session.to_string(),
        host_side,
        client_id: client_id
            .or_else(|| std::env::var("SWITCHYARD_CLIENT_ID").ok())
            .filter(|s| !s.is_empty()),
        terminal_env: terminal_env(),
        saved: SavedTerminal::save(),
        link: None,
    };
    let mut take = take_over;
    let mut launch = match runner.claim(take) {
        Err(CallError::Stopped) => return Ok(stopped_while_waiting()),
        answer if host_side => answer.map_err(host_claim_failed)?,
        answer => answer.map_err(Failure::from)?,
    };
    loop {
        take = false;
        let next = runner.run_one(&launch)?;
        launch = match next {
            Next::Done(code) => return Ok(code),
            Next::Restart => match runner.claim(take) {
                Err(CallError::Stopped) => return Ok(stopped_while_waiting()),
                answer => answer.map_err(Failure::from)?,
            },
            Next::WaitForHost => match runner.claim_waiting()? {
                Some(l) => l,
                None => return Ok(129),
            },
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_terminals_word_on_step_lists_goes_over_the_launch() {
        let name = switchyard_proto::CLAUDE_STEP_LISTS_VARIABLE;
        std::env::set_var(name, "0");
        let of_this_terminal = terminal_env();
        std::env::remove_var(name);
        assert!(of_this_terminal.contains(&(name.to_string(), "0".to_string())));
    }
}
