//! `yard connect`: reach a server of this agent by its name.
//!
//! `ssh` does the work, with options that nothing of the owner's configuration can loosen. The
//! password never passes through this process: `ssh` starts `yard` again to ask for it
//! ([`crate::askpass`]), and again to learn the accepted host key ([`crate::servers::host_key`]).

use crate::commands::{Ctx, Failure};
use crate::servers::{self, plain};
use crate::{askpass, client, paths, rdp, tools};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};
use switchyard_proto::{
    address_problem, key_file_ok, method, user_ok, Server, AUTH_KEY_FILE, AUTH_OWN, AUTH_PASSWORD,
    DETAIL_MISSING, DETAIL_NAME, DETAIL_OPEN, DETAIL_REFUSED, DETAIL_TIMEOUT, OUTCOME_FAILED,
    OUTCOME_HOST_KEY, OUTCOME_KEY_FILE, OUTCOME_NO_PROGRAM, OUTCOME_OK, OUTCOME_OLD_PROGRAM,
    OUTCOME_REFUSED, OUTCOME_UNREACHABLE, PROBLEM_HOST_KEY_CHANGED, PROBLEM_HOST_KEY_NEW,
    PROBLEM_REFUSED, PROTOCOL_RDP, PROTOCOL_SSH, STATE_NEEDS_YOU,
};

/// The exit code when the command did not run or the connection broke.
const NOT_RUN: i32 = 255;
/// Without a terminal and without `--timeout`.
const DEFAULT_LIMIT: u64 = 600;
const MAX_LIMIT: u64 = 86_400;
/// How often the list is asked while `ssh` runs.
const WATCH_EVERY: Duration = Duration::from_secs(15);
const CALL_TIMEOUT: Duration = Duration::from_secs(10);
/// Between SIGTERM and SIGKILL.
const KILL_AFTER: Duration = Duration::from_secs(5);
const TICK: Duration = Duration::from_millis(20);
/// Of what `ssh` wrote to stderr, what is kept to tell how it ended.
const TAIL: usize = 4096;
/// More than `ssh` writes about a host key. Beyond it nothing is held back.
const MAX_HELD: usize = 8192;

#[derive(Debug, Clone, clap::Args)]
pub struct ConnectArgs {
    /// The server's name
    pub name: String,
    /// Seconds until the command is ended (0: never). Without a terminal: 600
    #[arg(long, value_name = "SECONDS")]
    pub timeout: Option<u64>,
    /// Log in, run nothing, report
    #[arg(long)]
    pub check: bool,
    /// Session id (default: $SWITCHYARD_SESSION_ID)
    #[arg(long)]
    pub session: Option<String>,
    /// The command to run there
    #[arg(last = true)]
    pub command: Vec<String>,
}

/// How `ssh` is to be started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SshCommand {
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
}

/// The options of `docs/api.md`, "Servers". Of the server's fields only the port, the user, the
/// key file and the address get in, each as one argument; Core's answer is checked again, so
/// that none of them can be read as an option.
pub fn ssh_command(
    server: &Server,
    attempt: &str,
    yard: &Path,
    command: &[String],
    terminal: bool,
) -> Result<SshCommand, Failure> {
    let refused = |what: &str| Failure::new(format!("{what} of this server cannot be used."));
    let id = server.id.as_str();
    let plain_id = !id.starts_with('-')
        && (1..=64).contains(&id.len())
        && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    if !plain_id {
        return Err(refused("The id"));
    }
    if attempt.len() != 32 || !attempt.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f')) {
        return Err(Failure::new("no attempt to connect could be made"));
    }
    if server.protocol != PROTOCOL_SSH {
        return Err(refused("The protocol"));
    }
    if address_problem(&server.address).is_some() {
        return Err(refused("The address"));
    }
    if server.port == Some(0) {
        return Err(refused("The port"));
    }
    if server
        .user
        .as_deref()
        .is_some_and(|user| !user_ok(PROTOCOL_SSH, user))
    {
        return Err(refused("The user name"));
    }
    // It stands in quotes inside one option, where `ssh` expands `%` and `${…}`.
    let yard = yard
        .to_str()
        .filter(|p| !p.contains(['"', '\\', '\n', '\r']) && !p.contains("${"))
        .ok_or_else(|| Failure::new("the path of `yard` cannot be given to `ssh`"))?;

    let mut args: Vec<String> = Vec::new();
    let option = |args: &mut Vec<String>, value: &str| {
        args.push("-o".into());
        args.push(value.into());
    };
    let known = format!(
        "KnownHostsCommand=\"{}\" servers host-key {id} {attempt} %H %t %K",
        yard.replace('%', "%%")
    );
    for value in [
        "StrictHostKeyChecking=yes",
        "UserKnownHostsFile=/dev/null",
        "GlobalKnownHostsFile=/dev/null",
        &known,
        "UpdateHostKeys=no",
        "VerifyHostKeyDNS=no",
        "NoHostAuthenticationForLocalhost=no",
        "NumberOfPasswordPrompts=1",
        "ConnectTimeout=10",
        "ServerAliveInterval=15",
        "ServerAliveCountMax=3",
        "ClearAllForwardings=yes",
        "ForwardAgent=no",
        "ForwardX11=no",
        "Tunnel=no",
        "ControlMaster=no",
        "ControlPath=none",
        "PermitLocalCommand=no",
        "RemoteCommand=none",
        "LogLevel=ERROR",
    ] {
        option(&mut args, value);
    }
    match (server.auth.as_str(), server.key_file.as_deref()) {
        (AUTH_PASSWORD, _) => {
            option(&mut args, "PubkeyAuthentication=no");
            option(
                &mut args,
                "PreferredAuthentications=password,keyboard-interactive",
            );
        }
        (AUTH_KEY_FILE, Some(path)) if key_file_ok(path) => {
            args.extend(["-i".into(), path.into()]);
            option(&mut args, "IdentitiesOnly=yes");
            option(&mut args, "PreferredAuthentications=publickey");
        }
        (AUTH_OWN, _) => option(&mut args, "BatchMode=yes"),
        _ => return Err(refused("The way of signing in")),
    }
    if let Some(port) = server.port {
        args.extend(["-p".into(), port.to_string()]);
    }
    if let Some(user) = &server.user {
        args.extend(["-l".into(), user.clone()]);
    }
    args.push(if terminal { "-t" } else { "-T" }.into());
    args.extend(["--".into(), server.address.clone()]);
    args.extend(command.iter().cloned());

    let env = if server.auth == AUTH_OWN {
        Vec::new()
    } else {
        [
            ("SSH_ASKPASS", yard.to_string()),
            ("SSH_ASKPASS_REQUIRE", "force".to_string()),
            (askpass::VARIABLE, format!("{id}:{attempt}")),
        ]
        .map(|(k, v)| (k.to_string(), v))
        .to_vec()
    };
    Ok(SshCommand { args, env })
}

/// How long `ssh` may run.
pub fn time_limit(asked: Option<u64>, terminal: bool) -> Option<Duration> {
    let seconds = match asked {
        Some(seconds) => seconds,
        None if terminal => 0,
        None => DEFAULT_LIMIT,
    };
    (seconds > 0).then(|| Duration::from_secs(seconds))
}

/// `(outcome, detail)` of `servers.result`, from how `ssh` ended.
///
/// The last line decides: a jump host has an `ssh` of its own, whose refusal or unknown key is
/// followed by the line with which the connection to the server itself closed.
pub fn outcome(exit: i32, stderr_tail: &str) -> (&'static str, Option<String>) {
    if exit != NOT_RUN {
        return (OUTCOME_OK, None);
    }
    let lines: Vec<&str> = stderr_tail
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    // Nothing from `ssh` itself: the command ended with 255.
    let Some(last) = lines.last() else {
        return (OUTCOME_OK, None);
    };
    let unreachable = |detail: Option<&str>| (OUTCOME_UNREACHABLE, detail.map(String::from));
    if *last == "Host key verification failed." {
        return (OUTCOME_HOST_KEY, None);
    }
    // A file of the server that may not be read says "Permission denied" without the methods.
    let denied = last.contains(": Permission denied (") && last.ends_with(").");
    if denied
        || lines
            .iter()
            .any(|l| l.contains("Too many authentication failures"))
    {
        return (OUTCOME_REFUSED, None);
    }
    if last.starts_with("ssh: Could not resolve hostname") {
        return unreachable(Some(DETAIL_NAME));
    }
    if last.starts_with("Connection timed out during banner exchange") {
        return unreachable(Some(DETAIL_TIMEOUT));
    }
    if last.starts_with("ssh: connect to host ") {
        return unreachable(if last.ends_with("Connection refused") {
            Some(DETAIL_REFUSED)
        } else if last.ends_with("timed out") {
            Some(DETAIL_TIMEOUT)
        } else {
            None
        });
    }
    let mut detail = plain(last);
    let mut end = detail.len().min(200);
    while !detail.is_char_boundary(end) {
        end -= 1;
    }
    detail.truncate(end);
    (OUTCOME_FAILED, Some(detail))
}

fn say(message: &str) {
    let _ = writeln!(std::io::stderr(), "yard connect: {}", plain(message));
}

/// What the agent is told of a server that only the owner can go on with.
fn needs_the_user(server: &Server) -> String {
    let name = &server.name;
    let kind = server.problem.as_ref().map(|p| p.kind.as_str());
    let why = match kind {
        Some(PROBLEM_HOST_KEY_NEW) => "its key has to be accepted in Switchyard",
        Some(PROBLEM_HOST_KEY_CHANGED) => "its key has changed",
        Some(PROBLEM_REFUSED) if server.auth == AUTH_PASSWORD => "the server refused the login",
        _ => {
            return match &server.problem {
                Some(problem) => format!("{name}: {}", problem.text),
                None => format!("{name} needs the user. Wait for the user."),
            }
        }
    };
    format!("{name} needs the user: {why}. Wait for the user.")
}

/// The path of the `yard` that runs, as it was called: on a host it is a link to the Runner,
/// which is `yard` only under that name.
fn own_path() -> Option<PathBuf> {
    let called = PathBuf::from(std::env::args_os().next()?);
    if called.as_os_str().to_string_lossy().contains('/') {
        return std::path::absolute(called).ok();
    }
    tools::locate_in(called.to_str()?, None, std::env::var_os("PATH").as_deref())
        .or_else(|| std::env::current_exe().ok())
}

fn new_attempt() -> std::io::Result<String> {
    let mut bytes = [0u8; 16];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// Why there is no `ssh` that can be used: the outcome.
fn ssh_problem(ssh: &Path) -> Option<&'static str> {
    let child = Command::new(ssh)
        .arg("-V")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn();
    let Ok(mut child) = child else {
        return Some(OUTCOME_NO_PROGRAM);
    };
    let end = Instant::now() + CALL_TIMEOUT;
    while matches!(child.try_wait(), Ok(None)) && Instant::now() < end {
        std::thread::sleep(TICK);
    }
    if matches!(child.try_wait(), Ok(None)) {
        let _ = child.kill();
    }
    let mut said = String::new();
    if let Some(pipe) = child.stderr.take() {
        let _ = pipe.take(512).read_to_string(&mut said);
    }
    let _ = child.wait();
    let version = said.split_once("OpenSSH_").and_then(|(_, rest)| {
        let mut numbers = rest.split(|c: char| !c.is_ascii_digit());
        let major: u32 = numbers.next()?.parse().ok()?;
        let minor: u32 = numbers.next()?.parse().ok()?;
        Some((major, minor))
    });
    version
        .is_none_or(|v| v < (8, 5))
        .then_some(OUTCOME_OLD_PROGRAM)
}

/// What is wrong with a key file, without reading it: the detail and the sentence.
fn key_file_problem(path: &str, computer: &str) -> Option<(&'static str, String)> {
    let full = match (path.strip_prefix("~/"), std::env::var_os("HOME")) {
        (Some(below), Some(home)) => PathBuf::from(home).join(below),
        _ => PathBuf::from(path),
    };
    match std::fs::metadata(full) {
        Ok(found) if found.is_file() => (found.permissions().mode() & 0o077 != 0).then(|| {
            (
                DETAIL_OPEN,
                format!("Others can read {path}. Run `chmod 600 {path}`."),
            )
        }),
        _ => Some((
            DETAIL_MISSING,
            format!("There is no file {path} on {computer}."),
        )),
    }
}

/// What `yard` itself says of a server it could not reach.
fn could_not_reach(server: &Server, detail: Option<&str>, tail: &str) -> String {
    // The port `ssh` used may come from the owner's configuration.
    let port = tail
        .rsplit_once(" port ")
        .and_then(|(_, rest)| rest.split(':').next()?.parse::<u16>().ok())
        .or(server.port)
        .unwrap_or(22);
    let why = match detail {
        Some(DETAIL_REFUSED) => format!(": nothing answers on port {port}"),
        Some(DETAIL_TIMEOUT) => ": no answer in 10 seconds".into(),
        Some(DETAIL_NAME) => ": the name was not found".into(),
        _ => String::new(),
    };
    format!("{}: Could not reach {}{why}.", server.name, server.address)
}

fn report(
    ctx: &Ctx,
    session: &str,
    server: &Server,
    attempt: &str,
    outcome: &str,
    detail: Option<&str>,
) {
    let mut params = json!({"session_id": session, "id": server.id, "attempt": attempt,
        "revision": server.revision, "outcome": outcome});
    if let Some(detail) = detail {
        params["detail"] = Value::from(detail);
    }
    // How it ended is told either way; a Core that is not there misses only the report.
    let _ = client::call(
        &ctx.socket,
        method::SERVERS_RESULT,
        params,
        CALL_TIMEOUT,
        64 << 10,
    );
}

/// Signals this process was sent, to be passed on to `ssh`.
static SIGNAL: AtomicI32 = AtomicI32::new(0);

extern "C" fn on_signal(signal: libc::c_int) {
    SIGNAL.store(signal, Ordering::SeqCst);
}

fn pass_signals_on() {
    for signal in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
        // SAFETY: a zeroed sigaction with a handler that only stores to an atomic. A signal that
        // the caller ignores (nohup) stays ignored.
        unsafe {
            let mut old: libc::sigaction = std::mem::zeroed();
            libc::sigaction(signal, std::ptr::null(), &mut old);
            if old.sa_sigaction == libc::SIG_IGN {
                continue;
            }
            let mut act: libc::sigaction = std::mem::zeroed();
            act.sa_sigaction = on_signal as *const () as usize;
            act.sa_flags = libc::SA_RESTART;
            libc::sigemptyset(&mut act.sa_mask);
            libc::sigaction(signal, &act, std::ptr::null_mut());
        }
    }
}

/// The stderr of `ssh`, passed on as it comes. What it says about a host key is held back until
/// it is known to be about the server's own key.
#[derive(Default)]
struct Said {
    tail: Vec<u8>,
    held: Vec<u8>,
    holding: bool,
}

impl Said {
    fn take(&mut self, bytes: &[u8]) {
        self.tail.extend_from_slice(bytes);
        let over = self.tail.len().saturating_sub(TAIL);
        self.tail.drain(..over);
        let mut rest = bytes;
        if !self.holding {
            let mut at = 0;
            for line in bytes.split_inclusive(|b| *b == b'\n') {
                let text = String::from_utf8_lossy(line);
                if text.starts_with("@@@@@@@@@@")
                    || text.starts_with("Host key verification failed")
                    || (text.starts_with("No ") && text.contains("host key is known for"))
                {
                    self.holding = true;
                    break;
                }
                at += line.len();
            }
            pass(&bytes[..at]);
            rest = &bytes[at..];
        }
        self.held.extend_from_slice(rest);
        if self.held.len() > MAX_HELD {
            self.release();
        }
    }

    fn release(&mut self) {
        pass(&self.held);
        self.held.clear();
        self.holding = false;
    }
}

fn pass(bytes: &[u8]) {
    let _ = std::io::stderr().write_all(bytes);
}

/// How `ssh` ended.
struct Ended {
    code: Option<i32>,
    /// Why this process ended it.
    stopped: Option<Stopped>,
}

#[derive(Clone, Copy)]
enum Stopped {
    Time,
    Removed,
    Signal,
}

/// Waits for `ssh`, passing signals on and ending it when its time is over or its server is gone.
fn wait(
    child: &mut Child,
    group: bool,
    limit: Option<Duration>,
    gone: &AtomicBool,
) -> std::io::Result<Ended> {
    let pid = child.id() as libc::pid_t;
    let target = if group { -pid } else { pid };
    // SAFETY: a signal to our own child, which has not been collected, or to its group.
    let signal = |signal| unsafe { libc::kill(target, signal) };
    let began = Instant::now();
    let mut stopped = None;
    let mut kill_at = None;
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(Ended {
                code: status.code(),
                stopped,
            });
        }
        let passed = SIGNAL.swap(0, Ordering::SeqCst);
        if passed != 0 {
            signal(passed);
            stopped = stopped.or(Some(Stopped::Signal));
        }
        if kill_at.is_none() {
            let why = if gone.load(Ordering::SeqCst) {
                Some(Stopped::Removed)
            } else {
                limit
                    .is_some_and(|limit| began.elapsed() >= limit)
                    .then_some(Stopped::Time)
            };
            if why.is_some() {
                stopped = why;
                signal(libc::SIGTERM);
                kill_at = Some(Instant::now() + KILL_AFTER);
            }
        }
        if kill_at.is_some_and(|at| Instant::now() >= at) {
            signal(libc::SIGKILL);
        }
        std::thread::sleep(TICK);
    }
}

/// Raises `gone` when the server is removed or its address or login is another. An answer that
/// does not come changes nothing.
fn watch(ctx: &Ctx, session: &str, server: &Server, gone: Arc<AtomicBool>) {
    let ctx = Ctx {
        socket: ctx.socket.clone(),
        session: None,
    };
    let (session, id, revision) = (session.to_string(), server.id.clone(), server.revision);
    std::thread::spawn(move || loop {
        std::thread::sleep(WATCH_EVERY);
        let Ok((_, list)) = servers::fetch(&ctx, &session, CALL_TIMEOUT) else {
            continue;
        };
        if !list
            .servers
            .iter()
            .any(|s| s.id == id && s.revision == revision)
        {
            gone.store(true, Ordering::SeqCst);
            return;
        }
    });
}

/// The exit code: the command's, or 255.
pub fn run(ctx: &Ctx, args: ConnectArgs) -> i32 {
    connect(ctx, args).unwrap_or_else(|failure| {
        say(&failure.message);
        NOT_RUN
    })
}

fn connect(ctx: &Ctx, args: ConnectArgs) -> Result<i32, Failure> {
    if args.timeout.is_some_and(|seconds| seconds > MAX_LIMIT) {
        return Err(Failure::new("--timeout is at most 86400 seconds (a day)."));
    }
    let session = paths::session_id(args.session.clone()).ok_or_else(|| {
        Failure::new("no session id: pass --session or set SWITCHYARD_SESSION_ID")
    })?;
    let (_, list) = servers::fetch(ctx, &session, CALL_TIMEOUT)?;
    let Some(server) = list
        .servers
        .iter()
        .find(|s| s.name.eq_ignore_ascii_case(&args.name))
    else {
        let names: Vec<&str> = list.servers.iter().map(|s| s.name.as_str()).collect();
        return Err(Failure::new(if names.is_empty() {
            "This agent has no servers. Only the user can add one.".to_string()
        } else {
            format!(
                "there is no server named {}. The servers of this agent: {}.",
                args.name,
                names.join(", ")
            )
        }));
    };
    let name = &server.name;
    if !list.usable {
        let note = list
            .note
            .as_deref()
            .unwrap_or("Servers cannot be used now.");
        return Err(Failure::new(format!("{name}: {note}")));
    }
    if server.protocol == PROTOCOL_RDP && !args.command.is_empty() {
        return Err(Failure::new(rdp::takes_no_command(server)));
    }
    if server.state == STATE_NEEDS_YOU && !args.check {
        return Err(Failure::new(needs_the_user(server)));
    }
    if server.protocol == PROTOCOL_RDP {
        let ctx = Ctx {
            socket: ctx.socket.clone(),
            session: Some(session),
        };
        return Ok(rdp::check(&ctx, server));
    }
    if server.protocol != PROTOCOL_SSH {
        return Err(Failure::new(format!(
            "{name} uses {}, which this `yard` cannot connect to.",
            server.protocol
        )));
    }

    let attempt = new_attempt().map_err(|e| Failure::new(format!("no random numbers: {e}")))?;
    let yard = own_path().ok_or_else(|| Failure::new("cannot find the path of `yard`"))?;
    // SAFETY: isatty on the two standard descriptors.
    let terminal = !args.check && unsafe { libc::isatty(0) == 1 && libc::isatty(1) == 1 };
    // Windows' shells and every Unix shell know `exit`.
    let exit = ["exit".to_string()];
    let words: &[String] = if args.check { &exit } else { &args.command };
    let ssh = ssh_command(server, &attempt, &yard, words, terminal)?;

    let failed = |outcome, detail, sentence: String| {
        report(ctx, &session, server, &attempt, outcome, detail);
        Err(Failure::new(sentence))
    };
    if let (AUTH_KEY_FILE, Some(path)) = (server.auth.as_str(), server.key_file.as_deref()) {
        if let Some((detail, sentence)) = key_file_problem(path, &list.computer) {
            return failed(
                OUTCOME_KEY_FILE,
                Some(detail),
                format!("{name}: {sentence}"),
            );
        }
    }
    let program = std::env::var_os("SWITCHYARD_SSH")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| tools::locate("ssh"));
    let problem = match &program {
        Some(program) => ssh_problem(program),
        None => Some(OUTCOME_NO_PROGRAM),
    };
    let computer = &list.computer;
    let no_ssh = format!("{name}: There is no `ssh` program on {computer}.");
    let program = match (program, problem) {
        (Some(program), None) => program,
        (_, Some(OUTCOME_OLD_PROGRAM)) => {
            return failed(
                OUTCOME_OLD_PROGRAM,
                None,
                format!(
                    "{name}: The `ssh` on {computer} is too old: OpenSSH 8.5 or newer is needed."
                ),
            )
        }
        _ => return failed(OUTCOME_NO_PROGRAM, None, no_ssh),
    };

    let mut command = Command::new(program);
    command
        .args(&ssh.args)
        // Nothing of an outer connection gets into this one.
        .env_remove(askpass::VARIABLE)
        .envs(ssh.env.iter().map(|(k, v)| (k, v)))
        // For the two helpers that `ssh` starts.
        .env("SWITCHYARD_SOCKET", &ctx.socket)
        .env("SWITCHYARD_SESSION_ID", &session)
        .stderr(Stdio::piped());
    if args.check {
        command.stdin(Stdio::null()).stdout(Stdio::null());
    }
    // A group of its own, so that a jump host's `ssh` is ended with it. Not when it reads from
    // a terminal: from a background group it would be stopped there.
    // SAFETY: isatty on descriptor 0.
    let group = args.check || unsafe { libc::isatty(0) } != 1;
    if group {
        command.process_group(0);
    }
    #[cfg(target_os = "linux")]
    // SAFETY: prctl is async-signal-safe.
    unsafe {
        command.pre_exec(|| {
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
    pass_signals_on();
    let Ok(mut child) = command.spawn() else {
        return failed(OUTCOME_NO_PROGRAM, None, no_ssh);
    };

    let said = Arc::new(Mutex::new(Said::default()));
    let (done, all_read) = mpsc::channel();
    if let Some(mut pipe) = child.stderr.take() {
        let said = said.clone();
        std::thread::spawn(move || {
            let mut buffer = [0u8; 8192];
            loop {
                match pipe.read(&mut buffer) {
                    Ok(0) => break,
                    Ok(n) => said.lock().unwrap().take(&buffer[..n]),
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                    Err(_) => break,
                }
            }
            let _ = done.send(());
        });
    }
    let gone = Arc::new(AtomicBool::new(false));
    watch(ctx, &session, server, gone.clone());
    let ended = wait(&mut child, group, time_limit(args.timeout, terminal), &gone)
        .map_err(|e| Failure::new(format!("cannot wait for `ssh`: {e}")))?;
    // Something `ssh` left behind may hold the pipe open.
    let _ = all_read.recv_timeout(Duration::from_secs(2));

    let code = ended.code.unwrap_or(NOT_RUN);
    let mut said = said.lock().unwrap();
    let tail = String::from_utf8_lossy(&said.tail).into_owned();
    let (result, detail) = outcome(code, &tail);
    if result != OUTCOME_HOST_KEY {
        said.release();
    }
    match ended.stopped {
        Some(Stopped::Time) => {
            say(&format!(
                "{name}: stopped after {} seconds. What it started on the server may go on there.",
                args.timeout.unwrap_or(DEFAULT_LIMIT)
            ));
            return Ok(NOT_RUN);
        }
        Some(Stopped::Removed) => {
            say(&format!(
                "{name} was removed or changed: the connection was ended."
            ));
            return Ok(NOT_RUN);
        }
        // A refusal is reported however `ssh` was ended: it keeps the password back.
        Some(Stopped::Signal) if result != OUTCOME_REFUSED => return Ok(NOT_RUN),
        _ => {}
    }
    // `ssh` ended by a signal of someone else: how the login went is not known.
    if ended.code.is_none() {
        return Ok(NOT_RUN);
    }
    report(ctx, &session, server, &attempt, result, detail.as_deref());
    match result {
        OUTCOME_HOST_KEY | OUTCOME_REFUSED => {
            // Core's word on it, now that it has the report.
            let now = servers::fetch(ctx, &session, CALL_TIMEOUT)
                .ok()
                .and_then(|(_, list)| list.servers.into_iter().find(|s| s.id == server.id))
                .filter(|s| s.problem.is_some());
            say(&match now {
                Some(now) => needs_the_user(&now),
                None if result == OUTCOME_HOST_KEY => {
                    format!("{name}: the server's key is not the accepted one.")
                }
                None => {
                    format!(
                        "{name} needs the user: the server refused the login. Wait for the user."
                    )
                }
            });
        }
        OUTCOME_UNREACHABLE => say(&could_not_reach(server, detail.as_deref(), &tail)),
        OUTCOME_FAILED => say(&format!("{name}: the connection failed.")),
        _ => {}
    }
    Ok(code)
}
