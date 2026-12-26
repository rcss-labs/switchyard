//! The private server of one OpenCode agent: its password, its process and the way to talk to it.
//!
//! The password is made here, lives in this process's memory and in the environment of the two
//! programs, and goes into a header of requests to 127.0.0.1 and nowhere else: no file, no log,
//! no argument, no error text. The requests take no proxy of the environment and follow no
//! redirect.

use super::rules;
use base64::Engine;
use serde_json::Value;
use std::collections::VecDeque;
use std::io::Read;
use std::os::fd::AsRawFd;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use switchyard_proto::{Launch, LaunchHelper, HELPER_OPENCODE_SERVER};

pub const PASSWORD_VARIABLE: &str = "OPENCODE_PASSWORD";
/// Either one, true, keeps OpenCode from the configuration of the folder it works in: its
/// `opencode.json`, `.opencode/` with plugins and MCP servers, skills and rule files. The second
/// is the older name. They are set over everything else.
pub const NO_PROJECT_CONFIG: [(&str, &str); 2] = [
    ("OPENCODE_CONFIG_PROJECT_DISABLE", "1"),
    ("OPENCODE_DISABLE_PROJECT_CONFIG", "1"),
];
const LOOPBACK: &str = "127.0.0.1";
/// What the server prints on its stdout, before its port, once it listens.
const LISTENING: &str = "server listening on http://127.0.0.1:";
/// The server has this long to answer `/api/info`.
const START_LIMIT: Duration = Duration::from_secs(15);
/// After SIGTERM, before SIGKILL.
const STOP_LIMIT: Duration = Duration::from_secs(3);
const SHORTEST_STOP: Duration = Duration::from_millis(500);
/// Longest wait for the other servers that are starting. Then this one starts beside them.
const LOCK_LIMIT: Duration = Duration::from_secs(60);
const REQUEST_LIMIT: Duration = Duration::from_secs(5);
/// The message may take this long to be taken: without an answer it may have been taken or not.
pub const PROMPT_LIMIT: Duration = Duration::from_secs(30);
/// Of the server's output, the last of it is kept.
const KEPT_OUTPUT: usize = 4096;
const MAX_BODY: u64 = 16 << 20;
const LOOK: Duration = Duration::from_millis(50);

/// Never shown: `Debug` says only that there is one.
#[derive(Clone)]
pub struct Secret(String);

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret")
    }
}

impl Secret {
    /// 32 random bytes of the system.
    fn random() -> std::io::Result<Secret> {
        let mut bytes = [0u8; 32];
        std::fs::File::open("/dev/urandom")?.read_exact(&mut bytes)?;
        Ok(Secret(bytes.iter().map(|b| format!("{b:02x}")).collect()))
    }

    pub fn reveal(&self) -> &str {
        &self.0
    }
}

/// Requests to one server.
#[derive(Clone)]
pub struct Api {
    agent: ureq::Agent,
    port: u16,
    authorization: Secret,
}

impl Api {
    fn new(port: u16, password: &Secret) -> Api {
        let config = ureq::Agent::config_builder()
            .proxy(None)
            .max_redirects(0)
            .http_status_as_error(false)
            .timeout_connect(Some(REQUEST_LIMIT))
            .build();
        let pair = format!("opencode:{}", password.reveal());
        let encoded = base64::engine::general_purpose::STANDARD.encode(pair);
        Api {
            agent: config.into(),
            port,
            authorization: Secret(format!("Basic {encoded}")),
        }
    }

    pub fn url(&self) -> String {
        format!("http://{LOOPBACK}:{}", self.port)
    }

    /// The status and the body, `Null` when there is none or it is no JSON.
    fn answer(
        response: Result<ureq::http::Response<ureq::Body>, ureq::Error>,
    ) -> Option<(u16, Value)> {
        let mut response = response.ok()?;
        let status = response.status().as_u16();
        let body = response
            .body_mut()
            .with_config()
            .limit(MAX_BODY)
            .read_to_vec()
            .ok()?;
        Some((status, serde_json::from_slice(&body).unwrap_or(Value::Null)))
    }

    /// `path` begins with a slash. `None` when the server could not be asked.
    pub fn get(&self, path: &str) -> Option<(u16, Value)> {
        let request = self
            .agent
            .get(format!("{}{path}", self.url()))
            .config()
            .timeout_global(Some(REQUEST_LIMIT))
            .build()
            .header("Authorization", self.authorization.reveal());
        Self::answer(request.call())
    }

    pub fn post(&self, path: &str, body: &Value) -> Option<(u16, Value)> {
        self.post_within(path, body, REQUEST_LIMIT)
    }

    pub fn post_within(&self, path: &str, body: &Value, limit: Duration) -> Option<(u16, Value)> {
        let request = self
            .agent
            .post(format!("{}{path}", self.url()))
            .config()
            .timeout_global(Some(limit))
            .build()
            .header("Authorization", self.authorization.reveal())
            .header("Content-Type", "application/json");
        Self::answer(request.send(body.to_string().as_str()))
    }

    /// A stream that stays open, with no limit of time for its body.
    pub fn stream(&self, path: &str) -> Option<Box<dyn Read + Send>> {
        let response = self
            .agent
            .get(format!("{}{path}", self.url()))
            .config()
            .timeout_recv_response(Some(REQUEST_LIMIT))
            .build()
            .header("Authorization", self.authorization.reveal())
            .call()
            .ok()?;
        (response.status().as_u16() == 200)
            .then(|| Box::new(response.into_body().into_reader()) as Box<dyn Read + Send>)
    }
}

/// Refuses a helper that this does not know, or that would have the server heard from elsewhere.
pub fn check(helper: &LaunchHelper) -> Result<(), String> {
    if helper.kind != HELPER_OPENCODE_SERVER {
        return Err("Update Switchyard on this computer to use OpenCode.".into());
    }
    let refused =
        || Err("refused to start OpenCode's server: it would not listen on 127.0.0.1".to_string());
    let mut named = 0;
    let mut args = helper.argv.iter().skip(1);
    while let Some(arg) = args.next() {
        let host = match arg.strip_prefix("--hostname") {
            Some("") => args.next().map(String::as_str),
            Some(rest) => rest.strip_prefix('='),
            None if arg.starts_with("--mdns") => return refused(),
            // The server chooses it, and says which it took.
            None if arg == "--port" || arg.starts_with("--port=") => return refused(),
            None => continue,
        };
        if host != Some(LOOPBACK) {
            return refused();
        }
        named += 1;
    }
    if named == 0 || helper.argv.is_empty() {
        return refused();
    }
    Ok(())
}

pub enum ServerFailure {
    /// The terminal closed or `yard run` was told to end.
    Stopped,
    /// With the last of what the server printed.
    Failed(String),
}

pub struct Server {
    child: Child,
    api: Api,
    password: Secret,
    /// The port the server says it listens on. Until then `api` asks nobody.
    heard: Receiver<u16>,
    output: Arc<Mutex<VecDeque<u8>>>,
    ended: bool,
}

/// One server of the user starts at a time: two first starts at once on a new database end one of
/// them while it migrates.
struct Lock(#[allow(dead_code)] Option<std::fs::File>);

impl Lock {
    fn path() -> Option<PathBuf> {
        let absolute = |name| {
            std::env::var_os(name)
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
        };
        absolute("XDG_RUNTIME_DIR")
            .or_else(|| absolute("HOME"))
            .map(|d| d.join(".switchyard-opencode-start.lock"))
    }

    /// Without a lock file, or after a long wait, the start goes on without it.
    fn take(stop: &mut dyn FnMut() -> bool, say: &dyn Fn(&str)) -> Result<Lock, ServerFailure> {
        let Some(file) = Self::path().and_then(|path| {
            std::fs::OpenOptions::new()
                .create(true)
                .truncate(false)
                .write(true)
                .open(path)
                .ok()
        }) else {
            return Ok(Lock(None));
        };
        let began = Instant::now();
        let mut said = false;
        loop {
            // SAFETY: flock on a descriptor that is open; closing it releases the lock.
            if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
                return Ok(Lock(Some(file)));
            }
            if stop() {
                return Err(ServerFailure::Stopped);
            }
            if began.elapsed() >= LOCK_LIMIT {
                return Ok(Lock(None));
            }
            if !said && began.elapsed() >= Duration::from_millis(500) {
                said = true;
                say("Waiting for another OpenCode agent to start.");
            }
            std::thread::sleep(LOOK);
        }
    }
}

/// The port of a line that says exactly that the server listens on loopback.
fn port_of(line: &[u8]) -> Option<u16> {
    let line = std::str::from_utf8(line).ok()?;
    let digits = line.trim_end_matches('\r').strip_prefix(LISTENING)?;
    if !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok().filter(|port| *port != 0)
}

/// Longer than this, a line is not the one that names the port.
const LONGEST_LINE: usize = 200;

/// Keeps the last of a stream. With `port`, its first line that names a port is told there.
fn keep(
    mut from: impl Read + Send + 'static,
    ring: Arc<Mutex<VecDeque<u8>>>,
    mut port: Option<Sender<u16>>,
) {
    std::thread::spawn(move || {
        let mut buf = [0u8; 1024];
        let mut line = Vec::new();
        while let Ok(n @ 1..) = from.read(&mut buf) {
            if port.is_some() {
                for byte in &buf[..n] {
                    if *byte != b'\n' {
                        // One more than the longest says that it was too long.
                        if line.len() <= LONGEST_LINE {
                            line.push(*byte);
                        }
                        continue;
                    }
                    let found = (line.len() <= LONGEST_LINE).then(|| port_of(&line));
                    line.clear();
                    if let Some(found) = found.flatten() {
                        if let Some(port) = port.take() {
                            let _ = port.send(found);
                        }
                        break;
                    }
                }
            }
            let mut ring = ring.lock().unwrap();
            ring.extend(&buf[..n]);
            let over = ring.len().saturating_sub(KEPT_OUTPUT);
            ring.drain(..over);
        }
    });
}

/// Asks aside, so that a stop is heard while the answer is awaited. `None` when stopped: the
/// request is left to fail by itself when the server ends.
pub fn unless_stopped<T: Send + 'static>(
    stop: &mut dyn FnMut() -> bool,
    ask: impl FnOnce() -> T + Send + 'static,
) -> Option<T> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(ask());
    });
    loop {
        match rx.recv_timeout(LOOK) {
            Ok(answer) => return Some(answer),
            // The thread panicked: the start cannot go on.
            Err(RecvTimeoutError::Disconnected) => return None,
            Err(RecvTimeoutError::Timeout) if stop() => return None,
            Err(RecvTimeoutError::Timeout) => {}
        }
    }
}

enum Wait {
    Up,
    Exited,
    Silent,
    Stopped,
}

impl Server {
    /// Starts the server with `content` as its configuration's addition, waits until it says where it listens and until it answers there. It is tried once more when it
    /// ended by itself.
    pub fn start(
        helper: &LaunchHelper,
        launch: &Launch,
        terminal_env: &[(String, String)],
        content: Option<&str>,
        stop: &mut dyn FnMut() -> bool,
        say: &dyn Fn(&str),
    ) -> Result<Server, ServerFailure> {
        let _lock = Lock::take(stop, say)?;
        let mut second = false;
        loop {
            let mut server = Server::spawn(helper, launch, terminal_env, content)
                .map_err(|e| ServerFailure::Failed(format!("could not start it: {e}")))?;
            match server.wait_until_up(stop, say) {
                Wait::Up => return Ok(server),
                Wait::Stopped => return Err(ServerFailure::Stopped),
                Wait::Exited if !second => second = true,
                Wait::Exited | Wait::Silent => {
                    server.stop();
                    return Err(ServerFailure::Failed(server.last_words()));
                }
            }
        }
    }

    fn spawn(
        helper: &LaunchHelper,
        launch: &Launch,
        terminal_env: &[(String, String)],
        content: Option<&str>,
    ) -> std::io::Result<Server> {
        let password = Secret::random()?;
        let Some((program, args)) = helper.argv.split_first() else {
            return Err(std::io::Error::other("the launch has no program"));
        };
        let mut cmd = Command::new(program);
        cmd.args(args).args(["--port", "0"]);
        cmd.envs(&launch.env);
        cmd.envs(terminal_env.iter().map(|(k, v)| (k, v)));
        cmd.env(PASSWORD_VARIABLE, password.reveal());
        cmd.envs(NO_PROJECT_CONFIG);
        if let Some(content) = content {
            cmd.env(rules::CONTENT_VARIABLE, content);
        }
        if !launch.cwd.is_empty() {
            cmd.current_dir(&launch.cwd);
        }
        cmd.stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        switchyard_proto::process::close_inherited_fds(&mut cmd);
        // SAFETY: only async-signal-safe calls: setsid, signal, sigprocmask, prctl.
        unsafe {
            cmd.pre_exec(|| {
                // A session and process group of its own, without the agent's terminal.
                libc::setsid();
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
        let mut child = cmd.spawn()?;
        let output = Arc::new(Mutex::new(VecDeque::new()));
        let (tell, heard) = mpsc::channel();
        if let Some(out) = child.stdout.take() {
            keep(out, output.clone(), Some(tell));
        }
        if let Some(err) = child.stderr.take() {
            keep(err, output.clone(), None);
        }
        Ok(Server {
            child,
            api: Api::new(0, &password),
            password,
            heard,
            output,
            ended: false,
        })
    }

    fn wait_until_up(&mut self, stop: &mut dyn FnMut() -> bool, say: &dyn Fn(&str)) -> Wait {
        let began = Instant::now();
        let mut said = false;
        loop {
            if self.gone() {
                return Wait::Exited;
            }
            if self.api.port == 0 {
                self.api.port = self.heard.try_recv().unwrap_or(0);
            }
            // Nothing is sent, and the password above all, before our own server said where.
            if self.api.port != 0 {
                let api = self.api.clone();
                match unless_stopped(stop, move || api.get("/api/info")) {
                    Some(Some((200, _))) => return Wait::Up,
                    Some(_) => {}
                    None => return Wait::Stopped,
                }
            }
            if stop() {
                return Wait::Stopped;
            }
            if began.elapsed() >= START_LIMIT {
                return Wait::Silent;
            }
            if !said && began.elapsed() >= Duration::from_secs(3) {
                said = true;
                say("Waiting for OpenCode's server to answer.");
            }
            std::thread::sleep(LOOK);
        }
    }

    pub fn api(&self) -> &Api {
        &self.api
    }

    /// The screen's command, joined to this server.
    pub fn screen_args(&self, argv: &[String]) -> Vec<String> {
        let mut argv = argv.to_vec();
        argv.extend(["--server".to_string(), self.api.url()]);
        argv
    }

    /// Adds what the screen needs to the launch's environment: the password, the switches, and
    /// where a proxy is set, that the server is not to be asked through it.
    pub fn screen_env(
        &self,
        env: &mut std::collections::BTreeMap<String, String>,
        terminal_env: &[(String, String)],
    ) {
        env.insert(PASSWORD_VARIABLE.into(), self.password.reveal().into());
        env.extend(NO_PROJECT_CONFIG.map(|(k, v)| (k.to_string(), v.to_string())));
        let set = |name: &str| {
            env.get(name)
                .cloned()
                .or_else(|| {
                    let of_terminal = terminal_env.iter().find(|(k, _)| k == name);
                    of_terminal.map(|(_, v)| v.clone())
                })
                .or_else(|| std::env::var(name).ok())
                .filter(|v| !v.is_empty())
        };
        let proxied = [
            "HTTP_PROXY",
            "http_proxy",
            "HTTPS_PROXY",
            "https_proxy",
            "ALL_PROXY",
            "all_proxy",
        ]
        .iter()
        .any(|name| set(name).is_some());
        if !proxied {
            return;
        }
        let listed = set("NO_PROXY").or_else(|| set("no_proxy"));
        let list = match listed {
            Some(list) => format!("{list},{LOOPBACK}"),
            None => format!("{LOOPBACK},localhost"),
        };
        env.insert("NO_PROXY".into(), list.clone());
        env.insert("no_proxy".into(), list);
    }

    /// The server has ended. It may have been collected by the tracker of leftovers already.
    pub fn gone(&mut self) -> bool {
        !matches!(self.child.try_wait(), Ok(None))
    }

    /// SIGTERM to its process group, 3 s, then SIGKILL to the group.
    pub fn stop(&mut self) {
        self.stop_within(STOP_LIMIT);
    }

    /// The same when there is less time than 3 s; it keeps a short while to end by itself.
    pub fn stop_within(&mut self, limit: Duration) {
        let patience = limit.clamp(SHORTEST_STOP, STOP_LIMIT);
        if std::mem::replace(&mut self.ended, true) {
            return;
        }
        let group = self.child.id() as libc::pid_t;
        // True while the group has a member. Those that have ended are collected, so that they
        // do not count.
        let left = |child: &mut Child| {
            let _ = child.try_wait();
            // SAFETY: waitpid and signal 0 on our own child's process group.
            unsafe {
                while libc::waitpid(-group, std::ptr::null_mut(), libc::WNOHANG) > 0 {}
                libc::kill(-group, 0) == 0
            }
        };
        if !left(&mut self.child) {
            return;
        }
        for (signal, limit) in [
            (libc::SIGTERM, patience),
            (libc::SIGKILL, Duration::from_secs(2)),
        ] {
            // SAFETY: signalling the group of our own child, which still has a member.
            unsafe { libc::kill(-group, signal) };
            let end = Instant::now() + limit;
            while Instant::now() < end {
                if !left(&mut self.child) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    }

    /// The last of the server's output, without control characters and without the password.
    pub fn last_words(&self) -> String {
        let ring: Vec<u8> = self.output.lock().unwrap().iter().copied().collect();
        String::from_utf8_lossy(&ring)
            .replace(self.password.reveal(), "***")
            .replace(self.api.authorization.reveal(), "***")
            .chars()
            .filter(|c| *c == '\n' || !c.is_control())
            .collect::<String>()
            .trim()
            .to_string()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_secret_is_not_shown() {
        let secret = Secret::random().unwrap();
        assert_eq!(format!("{secret:?}"), "Secret");
        assert_eq!(secret.reveal().len(), 64);
    }

    #[test]
    fn a_helper_that_names_loopback_alone_is_taken() {
        let helper = |argv: &[&str]| LaunchHelper {
            kind: HELPER_OPENCODE_SERVER.into(),
            argv: argv.iter().map(|a| a.to_string()).collect(),
            first_message: None,
            next_message: None,
        };
        assert!(check(&helper(&["oc", "--hostname", "127.0.0.1", "--port", "1"])).is_err());
        assert!(check(&helper(&["oc", "serve", "--hostname", "127.0.0.1"])).is_ok());
        assert!(check(&helper(&["oc", "serve", "--hostname=127.0.0.1"])).is_ok());
        assert!(check(&helper(&["oc", "serve", "--hostname", "localhost"])).is_err());
        assert!(check(&helper(&["oc", "serve", "--hostname"])).is_err());
    }

    #[test]
    fn only_the_exact_line_names_a_port() {
        assert_eq!(
            port_of(b"server listening on http://127.0.0.1:36109"),
            Some(36109)
        );
        for line in [
            "server listening on http://127.0.0.1:0",
            "server listening on http://127.0.0.1:65536",
            "server listening on http://127.0.0.1:+80",
            "server listening on http://127.0.0.1:80 ",
            "server listening on http://127.0.0.1:",
            "server listening on http://127.0.0.10:80",
        ] {
            assert_eq!(port_of(line.as_bytes()), None, "{line}");
        }
    }
}
