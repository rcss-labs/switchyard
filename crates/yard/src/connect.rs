//! `yard connect`: reach a server of this agent by its name.
//!
//! `ssh` does the work, with options that nothing of the owner's configuration can loosen. The
//! password never passes through this process: `ssh` starts `yard` again to ask for it
//! ([`crate::askpass`]), and again to learn the accepted host key ([`crate::servers::host_key`]).

use crate::commands::{Ctx, Failure};
use crate::servers::{self, plain};
use crate::{askpass, client, paths, query, rdp, tools};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::ToSocketAddrs;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};
use switchyard_proto::databases::is_database;
use switchyard_proto::{
    address_problem, key_file_ok, method, user_ok, Server, AUTH_KEY_FILE, AUTH_OWN, AUTH_PASSWORD,
    DETAIL_MISSING, DETAIL_NAME, DETAIL_OPEN, DETAIL_REFUSED, DETAIL_TIMEOUT, OUTCOME_FAILED,
    OUTCOME_HOST_KEY, OUTCOME_KEY_FILE, OUTCOME_NO_PROGRAM, OUTCOME_OK, OUTCOME_OLD_PROGRAM,
    OUTCOME_REFUSED, OUTCOME_UNREACHABLE, PROBLEM_HOST_KEY_CHANGED, PROBLEM_HOST_KEY_NEW,
    PROBLEM_KEY_FILE, PROBLEM_NO_PROGRAM, PROBLEM_OLD_PROGRAM, PROBLEM_REFUSED, PROTOCOL_RDP,
    PROTOCOL_SSH, STATE_NEEDS_YOU,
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
    /// Seconds until ssh is ended (0: never). Without a terminal: 600. The command
    /// may still run on the server after that, after Ctrl-C or after a kill, as with
    /// plain ssh. To end it there: `timeout 60 COMMAND` (Linux)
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

    // `ssh` gives this one to the shell, which `ssh_command` makes `/bin/sh`.
    let logged_in = format!(
        "LocalCommand='{}' servers logged-in {id} {attempt}",
        yard.replace('\'', "'\\''").replace('%', "%%")
    );

    let mut args: Vec<String> = Vec::new();
    let option = |args: &mut Vec<String>, value: &str| {
        args.push("-o".into());
        args.push(value.into());
    };
    let known = format!(
        "KnownHostsCommand=\"{}\" servers host-key {id} {attempt} %H %t %K",
        yard
    );
    for value in [
        // First: OpenSSH 8.5 and 8.6 do not know three of these, and a configuration may name
        // what another computer's ssh knows. It replaces the configuration's own list, hence
        // all. An option ssh does not know is one it cannot honour, and without
        // KnownHostsCommand it knows no key and stops.
        "IgnoreUnknown=*",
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
        "PermitLocalCommand=yes",
        &logged_in,
        "RemoteCommand=none",
        "LogLevel=ERROR",
        "AddKeysToAgent=no",
        #[cfg(target_os = "macos")]
        "UseKeychain=no",
        "ForkAfterAuthentication=no",
        "SessionType=default",
        "StdinNull=no",
        // A host certificate would be trusted through an authority, never accepted as a key.
        "HostKeyAlgorithms=-*-cert-v01@openssh.com",
    ] {
        option(&mut args, value);
    }
    match (server.auth.as_str(), server.key_file.as_deref()) {
        (AUTH_PASSWORD, _) => {
            option(&mut args, "BatchMode=no");
            option(&mut args, "PasswordAuthentication=yes");
            option(&mut args, "KbdInteractiveAuthentication=yes");
            option(&mut args, "PubkeyAuthentication=no");
            option(
                &mut args,
                "PreferredAuthentications=password,keyboard-interactive",
            );
        }
        (AUTH_KEY_FILE, Some(path)) if key_file_ok(path) => {
            args.extend(["-i".into(), path.into()]);
            option(&mut args, "IdentitiesOnly=yes");
            option(&mut args, "BatchMode=no");
            option(&mut args, "PubkeyAuthentication=yes");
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

    let mut env = vec![
        ("SHELL", "/bin/sh".to_string()),
        (servers::REVISION_VARIABLE, server.revision.to_string()),
    ];
    if server.auth != AUTH_OWN {
        env.extend([
            ("SSH_ASKPASS", yard.to_string()),
            ("SSH_ASKPASS_REQUIRE", "force".to_string()),
            (askpass::VARIABLE, format!("{id}:{attempt}")),
        ]);
    }
    let env = env.into_iter().map(|(k, v)| (k.to_string(), v)).collect();
    Ok(SshCommand { args, env })
}

/// The line with which the `LocalCommand` of a tunnel tells `yard` that the login worked.
pub(crate) fn logged_in_mark(attempt: &str) -> String {
    format!("switchyard-logged-in:{attempt}")
}

/// `address:port` as `-W` takes it.
pub(crate) fn forward_target((address, port): (&str, u16)) -> String {
    if address.contains(':') {
        format!("[{address}]:{port}")
    } else {
        format!("{address}:{port}")
    }
}

/// The `ssh` of a database that is reached through `server`: `ssh_command` with `-W` to the
/// target and no command. Its `LocalCommand` gets `</dev/null >/dev/null`: it shares the stdin
/// and stdout of `ssh`, which are the tunnel. It then says [`logged_in_mark`] on stderr, so that
/// `yard` knows of the login.
pub fn forward_command(
    server: &Server,
    attempt: &str,
    yard: &Path,
    target: (&str, u16),
) -> Result<SshCommand, Failure> {
    if address_problem(target.0).is_some() || target.1 == 0 {
        return Err(Failure::new("The address of the database cannot be used."));
    }
    let mut ssh = ssh_command(server, attempt, yard, &[], false)?;
    for arg in &mut ssh.args {
        if arg.starts_with("LocalCommand=") {
            arg.push_str(&format!(
                " </dev/null >/dev/null; echo {} >&2",
                logged_in_mark(attempt)
            ));
        }
    }
    // Before `--` and the server's address, which end the list.
    let at = ssh.args.len() - 2;
    ssh.args
        .splice(at..at, ["-W".to_string(), forward_target(target)]);
    Ok(ssh)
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

/// The `detail` of `failed`: words of `yard` only. A line of stderr may be the remote
/// command's, and what a server prints is shown to nobody.
const DETAIL_CLOSED: &str = "ssh: the connection was closed";
const DETAIL_UNKNOWN: &str = "ssh ended with 255";
const DETAIL_TIME_LIMIT: &str = "yard: stopped at the time limit";
const DETAIL_REMOVED: &str = "yard: the server was removed or changed";
const DETAIL_SIGNAL: &str = "yard: told to end";
const DETAIL_NO_KEY_ANSWER: &str = "yard: Switchyard could not be asked about the key";
const DETAIL_JUMP: &str = "yard: the jump host asks for a password";
/// Of an `ssh` that carried a database and was ended when the call was over.
pub(crate) const DETAIL_DONE: &str = "yard: the database call ended";

fn last_line(tail: &str) -> Option<&str> {
    tail.lines().map(str::trim).rfind(|l| !l.is_empty())
}

/// `user@host: Permission denied (methods).`, as `ssh` says it. A file of the server that may not
/// be read is said without the methods.
fn denied(line: &str) -> bool {
    line.contains(": Permission denied (") && line.ends_with(").")
}

/// Whether "Too many authentication failures" was said of our server: then the line that ended
/// the connection is about it. A jump host says it too, but the line of the connection to the
/// server follows. Through a jump host `ssh` has no address of the server, and says `UNKNOWN`.
fn too_many_of(tail: &str, last: &str, names: &[String]) -> bool {
    let Some(from) = last
        .strip_prefix("Disconnected from ")
        .or_else(|| last.strip_prefix("Received disconnect from "))
        .and_then(|rest| rest.split_once(" port "))
        .map(|(from, _)| from)
    else {
        return false;
    };
    tail.contains("Too many authentication failures")
        && (names.is_empty()
            || from == "UNKNOWN"
            || names.iter().any(|name| {
                name.rsplit_once('@')
                    .is_some_and(|(_, host)| host.eq_ignore_ascii_case(from))
            }))
}

/// `(outcome, detail)` of `servers.result`, from how an `ssh` that did not log in ended.
/// `names` are the `user@host` under which `ssh` may name the server; a refusal of another one is
/// not the server's. Empty: not known, and then any refusal counts.
///
/// The last line decides: a jump host has an `ssh` of its own, whose refusal or unknown key is
/// followed by the line with which the connection to the server itself closed.
pub fn outcome(
    exit: i32,
    stderr_tail: &str,
    names: &[String],
) -> (&'static str, Option<&'static str>) {
    if exit != NOT_RUN {
        return (OUTCOME_OK, None);
    }
    // At LogLevel=ERROR `ssh` says nothing when the server closes the connection.
    let Some(last) = last_line(stderr_tail) else {
        return (OUTCOME_FAILED, Some(DETAIL_UNKNOWN));
    };
    let unreachable = |detail| (OUTCOME_UNREACHABLE, detail);
    if last == "Host key verification failed." {
        return (OUTCOME_HOST_KEY, None);
    }
    let by_the_server = || {
        names.is_empty()
            || last
                .split_once(": ")
                .is_some_and(|(who, _)| names.iter().any(|name| who.eq_ignore_ascii_case(name)))
    };
    if (denied(last) && by_the_server()) || too_many_of(stderr_tail, last, names) {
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
    let closed = ["Connection closed", "Connection reset"]
        .iter()
        .any(|said| last.contains(said));
    let detail = if closed {
        DETAIL_CLOSED
    } else {
        DETAIL_UNKNOWN
    };
    (OUTCOME_FAILED, Some(detail))
}

/// The `user@host` under which `ssh` may name the server in its messages, with the owner's
/// configuration applied: by its host name and by each address of it. Asked of `ssh` itself,
/// which connects to nothing for it.
fn names_itself(program: &Path, args: &[String]) -> Vec<String> {
    let said = Command::new(program)
        .arg("-G")
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output();
    let Some(said) = said.ok().filter(|o| o.status.success()) else {
        return Vec::new();
    };
    let said = String::from_utf8_lossy(&said.stdout);
    let value = |key: &str| {
        said.lines()
            .find_map(|l| l.strip_prefix(key)?.strip_prefix(' '))
    };
    let (Some(user), Some(host)) = (value("user"), value("hostname")) else {
        return Vec::new();
    };
    let addresses = (host, 0).to_socket_addrs().into_iter().flatten();
    std::iter::once(host.to_string())
        .chain(addresses.map(|a| a.ip().to_string()))
        .map(|host| format!("{user}@{host}"))
        .collect()
}

fn say(message: &str) {
    let _ = writeln!(std::io::stderr(), "yard connect: {}", plain(message));
}

/// What the agent is told of a server that only the owner can go on with.
pub(crate) fn needs_the_user(server: &Server) -> String {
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
pub(crate) fn own_path() -> Option<PathBuf> {
    let called = PathBuf::from(std::env::args_os().next()?);
    if called.as_os_str().to_string_lossy().contains('/') {
        return std::path::absolute(called).ok();
    }
    tools::locate_in(called.to_str()?, None, std::env::var_os("PATH").as_deref())
        .or_else(|| std::env::current_exe().ok())
}

pub(crate) fn new_attempt() -> std::io::Result<String> {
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

/// Tells Core how it ended, and answers whether Core knows of a login in this attempt: then
/// what `ssh` ended with is the command's own.
pub(crate) fn report(
    ctx: &Ctx,
    session: &str,
    server: &Server,
    attempt: &str,
    outcome: &str,
    detail: Option<&str>,
) -> bool {
    let mut params = json!({"session_id": session, "id": server.id, "attempt": attempt,
        "revision": server.revision, "outcome": outcome});
    if let Some(detail) = detail {
        params["detail"] = Value::from(detail);
    }
    // How it ended is told either way; a Core that is not there misses only the report.
    client::call(
        &ctx.socket,
        method::SERVERS_RESULT,
        params,
        CALL_TIMEOUT,
        64 << 10,
    )
    .is_ok_and(|answer| answer["logged_in"] == Value::Bool(true))
}

/// `ssh` runs on only as long as `yard` does, also when `yard` is killed: a shell that reads from
/// a pipe of ours ends it when the pipe closes without a word. It is in a group of its own, so
/// that what ends `yard`'s group leaves it.
pub(crate) fn supervise(target: libc::pid_t) -> std::io::Result<Child> {
    const SCRIPT: &str = "read -r word || \
        { kill -s TERM -- \"$1\" && { sleep 5; kill -s KILL -- \"$1\"; }; }";
    Command::new("/bin/sh")
        .args(["-c", SCRIPT, "yard-supervisor", &target.to_string()])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
}

/// `ssh` has ended: nothing is left to end.
pub(crate) fn dismiss(supervisor: Option<Child>) {
    let Some(mut supervisor) = supervisor else {
        return;
    };
    if let Some(mut pipe) = supervisor.stdin.take() {
        let _ = pipe.write_all(b"done\n");
    }
    let _ = supervisor.wait();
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
        // The helper's word to `yard` is not for the caller.
        let bytes: Vec<u8> = bytes
            .split_inclusive(|b| *b == b'\n')
            .filter(|line| !line.starts_with(askpass::MARK.as_bytes()))
            .flatten()
            .copied()
            .collect();
        let bytes = bytes.as_slice();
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

/// The `ssh` to start for `server`. When its key file or the program will not do, that is
/// reported and said.
pub(crate) fn ssh_program(
    ctx: &Ctx,
    session: &str,
    server: &Server,
    attempt: &str,
    computer: &str,
) -> Result<PathBuf, Failure> {
    let name = &server.name;
    let failed = |outcome, detail, sentence: String| {
        report(ctx, session, server, attempt, outcome, detail);
        Err(Failure::new(sentence))
    };
    if let (AUTH_KEY_FILE, Some(path)) = (server.auth.as_str(), server.key_file.as_deref()) {
        if let Some((detail, sentence)) = key_file_problem(path, computer) {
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
    let no_ssh = format!("{name}: There is no `ssh` program on {computer}.");
    match (program, problem) {
        (Some(program), None) => Ok(program),
        (_, Some(OUTCOME_OLD_PROGRAM)) => failed(
            OUTCOME_OLD_PROGRAM,
            None,
            format!("{name}: The `ssh` on {computer} is too old: OpenSSH 8.5 or newer is needed."),
        ),
        _ => failed(OUTCOME_NO_PROGRAM, None, no_ssh),
    }
}

/// `ssh` as it is started, with its environment, stderr piped and, with `group`, a process
/// group of its own. It is sent SIGTERM when the thread that starts it ends (Linux).
pub(crate) fn ssh_process(
    program: &Path,
    ssh: &SshCommand,
    ctx: &Ctx,
    session: &str,
    group: bool,
) -> Command {
    let mut command = Command::new(program);
    command
        .args(&ssh.args)
        // Nothing of an outer connection gets into this one.
        .env_remove(askpass::VARIABLE)
        .envs(ssh.env.iter().map(|(k, v)| (k, v)))
        // So that the password helper knows which `ssh` asks it.
        .env(askpass::YARD_VARIABLE, std::process::id().to_string())
        // For the two helpers that `ssh` starts.
        .env("SWITCHYARD_SOCKET", &ctx.socket)
        .env("SWITCHYARD_SESSION_ID", session)
        .stderr(Stdio::piped());
    if group {
        command.process_group(0);
    }
    #[cfg(target_os = "linux")]
    let parent = std::process::id() as libc::pid_t;
    #[cfg(target_os = "linux")]
    // SAFETY: prctl and getppid are async-signal-safe.
    unsafe {
        command.pre_exec(move || {
            libc::prctl(
                libc::PR_SET_PDEATHSIG,
                libc::SIGTERM as libc::c_ulong,
                0,
                0,
                0,
            );
            // A `yard` that ended before this took effect sends no signal any more.
            if libc::getppid() != parent {
                return Err(std::io::Error::from_raw_os_error(libc::ESRCH));
            }
            Ok(())
        });
    }
    command
}

/// Ends an `ssh` that leads its group: SIGTERM, and SIGKILL after a while.
pub(crate) fn end(child: &mut Child) {
    let group = -(child.id() as libc::pid_t);
    // SAFETY: a signal to the group of our own child, which has not been collected.
    unsafe { libc::kill(group, libc::SIGTERM) };
    let kill_at = Instant::now() + KILL_AFTER;
    while matches!(child.try_wait(), Ok(None)) {
        if Instant::now() >= kill_at {
            // SAFETY: as above.
            unsafe { libc::kill(group, libc::SIGKILL) };
            let _ = child.wait();
            return;
        }
        std::thread::sleep(TICK);
    }
}

/// How an `ssh` that has ended is to be reported.
pub(crate) struct Verdict {
    pub(crate) result: &'static str,
    pub(crate) detail: Option<&'static str>,
    /// Its stderr, without the helper's words to `yard`.
    pub(crate) tail: String,
    /// A jump host asked for a password.
    jump: bool,
    /// Core gave no answer about the key.
    unasked: bool,
}

/// From the exit code (`None`: a signal), what was on stderr, and why `yard` ended it.
pub(crate) fn verdict(
    code: Option<i32>,
    said: &[u8],
    stopped: Option<&'static str>,
    attempt: &str,
    program: &Path,
    args: &[String],
) -> Verdict {
    let unknown = code.is_none().then_some(DETAIL_UNKNOWN);
    let code = code.unwrap_or(NOT_RUN);
    let mut tail = String::from_utf8_lossy(said).into_owned();
    // Whether the helper ended an `ssh` rather than let it send nothing, and whose.
    let marked = |whose| tail.contains(&format!("{}{attempt}:{whose}", askpass::MARK));
    let jump = marked(askpass::OF_A_JUMP_HOST);
    let unanswered = marked(askpass::OF_THE_SERVER);
    let no_key_answer = marked(askpass::NO_KEY_ANSWER);
    tail = tail
        .lines()
        .filter(|line| !line.starts_with(askpass::MARK))
        .map(|line| format!("{line}\n"))
        .collect();
    let refusal = code == NOT_RUN
        && (last_line(&tail).is_some_and(denied)
            || tail.contains("Too many authentication failures"));
    let names = if refusal {
        names_itself(program, args)
    } else {
        Vec::new()
    };
    let (mut result, mut detail) = outcome(code, &tail, &names);
    // A refusal is reported however `ssh` was ended: it keeps the password back.
    if let Some(why) = stopped.or(unknown).filter(|_| result != OUTCOME_REFUSED) {
        (result, detail) = (OUTCOME_FAILED, Some(why));
    }
    // Without a key from Core `ssh` stops at the host key, whatever the server showed.
    let unasked = no_key_answer && result == OUTCOME_HOST_KEY;
    if unasked {
        (result, detail) = (OUTCOME_FAILED, Some(DETAIL_NO_KEY_ANSWER));
    }
    if jump {
        (result, detail) = (OUTCOME_FAILED, Some(DETAIL_JUMP));
    } else if unanswered {
        (result, detail) = (OUTCOME_REFUSED, None);
    }
    Verdict {
        result,
        detail,
        tail,
        jump,
        unasked,
    }
}

/// What is said of an attempt without a login, after it was reported.
pub(crate) fn why(ctx: &Ctx, session: &str, server: &Server, verdict: &Verdict) -> Option<String> {
    let name = &server.name;
    Some(match verdict.result {
        OUTCOME_HOST_KEY | OUTCOME_REFUSED => {
            // Core's word on it, now that it has the report.
            let now = servers::fetch(ctx, session, CALL_TIMEOUT)
                .ok()
                .and_then(|(_, list)| list.servers.into_iter().find(|s| s.id == server.id))
                .filter(|s| s.problem.is_some());
            match now {
                Some(now) => needs_the_user(&now),
                None if verdict.result == OUTCOME_HOST_KEY => {
                    format!("{name}: the server's key is not the accepted one.")
                }
                None => {
                    format!(
                        "{name} needs the user: the server refused the login. Wait for the user."
                    )
                }
            }
        }
        OUTCOME_UNREACHABLE => could_not_reach(server, verdict.detail, &verdict.tail),
        OUTCOME_FAILED if verdict.jump => {
            format!("{name}: the jump host asks for a password; only keys work on a jump host.")
        }
        OUTCOME_FAILED if verdict.unasked => format!(
            "{name}: Switchyard could not be asked about the server's key, so nothing was sent. \
             Try again."
        ),
        OUTCOME_FAILED => format!("{name}: the connection failed."),
        _ => return None,
    })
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
    if is_database(&server.protocol) {
        if args.check {
            return Ok(query::check(ctx, &session, &list, server));
        }
        return Err(Failure::new(format!(
            "{name} is a database. Use `yard query {name}`."
        )));
    }
    if server.protocol == PROTOCOL_RDP && !args.command.is_empty() {
        return Err(Failure::new(rdp::takes_no_command(server)));
    }
    // A check logs in too, and an agent can run one. It passes where no login was refused: the
    // owner's own try has Core clear a refusal first, and nothing else ends these problems.
    let checks_through = args.check
        && server.problem.as_ref().is_some_and(|p| {
            [
                PROBLEM_HOST_KEY_NEW,
                PROBLEM_HOST_KEY_CHANGED,
                PROBLEM_KEY_FILE,
                PROBLEM_NO_PROGRAM,
                PROBLEM_OLD_PROGRAM,
            ]
            .contains(&p.kind.as_str())
        });
    if server.state == STATE_NEEDS_YOU && !checks_through {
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

    let program = ssh_program(ctx, &session, server, &attempt, &list.computer)?;

    // A group of its own, so that a jump host's `ssh` is ended with it. Not when it reads from
    // a terminal: from a background group it would be stopped there.
    // SAFETY: isatty on descriptor 0.
    let group = args.check || unsafe { libc::isatty(0) } != 1;
    let mut command = ssh_process(&program, &ssh, ctx, &session, group);
    if args.check {
        command.stdin(Stdio::null()).stdout(Stdio::null());
    }
    pass_signals_on();
    let Ok(mut child) = command.spawn() else {
        report(ctx, &session, server, &attempt, OUTCOME_NO_PROGRAM, None);
        let computer = &list.computer;
        return Err(Failure::new(format!(
            "{name}: There is no `ssh` program on {computer}."
        )));
    };
    let pid = child.id() as libc::pid_t;
    let supervisor = supervise(if group { -pid } else { pid })
        .inspect_err(|e| say(&format!("nothing watches over `ssh`: {e}")))
        .ok();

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
    dismiss(supervisor);
    // Something `ssh` left behind may hold the pipe open.
    let _ = all_read.recv_timeout(Duration::from_secs(2));

    let code = ended.code.unwrap_or(NOT_RUN);
    let mut said = said.lock().unwrap();
    let stopped = ended.stopped.map(|why| match why {
        Stopped::Time => DETAIL_TIME_LIMIT,
        Stopped::Removed => DETAIL_REMOVED,
        Stopped::Signal => DETAIL_SIGNAL,
    });
    let verdict = verdict(
        ended.code, &said.tail, stopped, &attempt, &program, &ssh.args,
    );
    let (result, detail) = (verdict.result, verdict.detail);
    let logged_in = report(ctx, &session, server, &attempt, result, detail);
    // What looks like `ssh` on a host key is, after a login, the command's own.
    if logged_in || (result != OUTCOME_HOST_KEY && !verdict.unasked) {
        said.release();
    }
    match ended.stopped {
        Some(Stopped::Time) => {
            say(&format!(
                "{name}: stopped after {} seconds. The command may still run on the server. To end it there, run it as `timeout 60 COMMAND` (Linux).",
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
        Some(Stopped::Signal) => return Ok(NOT_RUN),
        None => {}
    }
    if logged_in {
        if code == NOT_RUN {
            say(&format!(
                "{name}: the command ended with 255, or the connection broke."
            ));
        }
        return Ok(code);
    }
    if let Some(sentence) = why(ctx, &session, server, &verdict) {
        say(&sentence);
    }
    Ok(code)
}
