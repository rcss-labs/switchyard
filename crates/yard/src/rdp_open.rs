//! "Open": the RDP program of this computer, and what it is given.

use crate::commands::Ctx;
use crate::rdp::{self, Attempt, Certificate, Login, Setup, PORT};
use crate::tools;
use serde_json::json;
use std::ffi::OsStr;
use std::io::{BufRead, BufReader, Read, Write};
use std::fs::File;
use std::os::fd::{FromRawFd, OwnedFd};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};
use switchyard_proto::{self as proto, method, Server, Servers};

/// Which desktop's own programs count after FreeRDP.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum System {
    MacOs,
    Kde,
    Gnome,
}

impl System {
    pub fn current() -> Self {
        let kde = std::env::var("XDG_CURRENT_DESKTOP")
            .is_ok_and(|desktop| desktop.to_ascii_uppercase().contains("KDE"));
        match (cfg!(target_os = "macos"), kde) {
            (true, _) => Self::MacOs,
            (false, true) => Self::Kde,
            (false, false) => Self::Gnome,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Told by its name: on some systems the plain names are version 3 too.
    FreeRdp2,
    FreeRdp3,
    WindowsApp,
    Krdc,
    Connections,
    Remmina,
}

impl Kind {
    pub fn is_freerdp(self) -> bool {
        matches!(self, Kind::FreeRdp2 | Kind::FreeRdp3)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub kind: Kind,
    pub path: PathBuf,
}

/// What is written to FreeRDP's standard input, and nowhere else.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct StdinPlan {
    /// FreeRDP was told to ask for the password.
    pub asks: bool,
    password: String,
}

impl StdinPlan {
    pub fn fill(&mut self, password: String) {
        self.password = password;
    }

    /// The answer to the one question, or nothing.
    pub fn bytes(&self) -> Vec<u8> {
        if !self.asks {
            return Vec::new();
        }
        format!("{}\n", self.password).into_bytes()
    }
}

impl std::fmt::Debug for StdinPlan {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StdinPlan")
            .field("asks", &self.asks)
            .field("password", &"<redacted>")
            .finish()
    }
}

/// The folders of `path`; on macOS also where Homebrew puts programs (an app started from Finder
/// has a short PATH) and where applications are.
pub fn search_folders(path: Option<&OsStr>, home: Option<&Path>, system: System) -> Vec<PathBuf> {
    let mut folders: Vec<PathBuf> = path
        .into_iter()
        .flat_map(std::env::split_paths)
        .filter(|folder| folder.is_absolute())
        .collect();
    if system == System::MacOs {
        folders.extend(["/opt/homebrew/bin", "/usr/local/bin", "/Applications"].map(Into::into));
        folders.extend(home.map(|home| home.join("Applications")));
    }
    folders
}

/// Where FreeRDP is looked for. It is given the password, so a folder that any program can put
/// on the `PATH` does not count.
pub fn freerdp_folders(system: System) -> Vec<PathBuf> {
    let folders: [&str; 3] = match system {
        System::MacOs => ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin"],
        _ => ["/usr/bin", "/usr/local/bin", "/run/current-system/sw/bin"],
    };
    folders.map(PathBuf::from).into()
}

/// FreeRDP first, looked for in the folders of `trusted`, then the desktop's own, looked for in
/// those of `path`.
pub fn programs(trusted: &[PathBuf], path: &[PathBuf], system: System) -> Option<Found> {
    freerdp(trusted, system).or_else(|| desktops_own(path, system))
}

/// Owned by root or by the user, and writable by nobody else: not by others, and by a group only
/// by root's, or the administrators' of a Mac (Homebrew).
fn owners_only(path: &Path) -> bool {
    let Ok(meta) = path.metadata() else {
        return false;
    };
    let administrators = |gid| gid == 0 || (cfg!(target_os = "macos") && gid == 80);
    // SAFETY: geteuid has no preconditions.
    let user = unsafe { libc::geteuid() };
    (meta.uid() == 0 || meta.uid() == user)
        && meta.mode() & 0o002 == 0
        && (meta.mode() & 0o020 == 0 || administrators(meta.gid()))
}

/// The file, its folder, and where a link leads to.
fn unchangeable(program: &Path) -> bool {
    let Ok(real) = program.canonicalize() else {
        return false;
    };
    let folders = [program.parent(), real.parent()];
    owners_only(&real) && folders.into_iter().all(|f| f.is_some_and(owners_only))
}

fn absolute(path: &[PathBuf]) -> impl Iterator<Item = &PathBuf> {
    path.iter().filter(|folder| folder.is_absolute())
}

fn first(
    path: &[PathBuf],
    names: &[(&str, Kind)],
    fits: fn(&Path) -> bool,
) -> Option<Found> {
    names.iter().find_map(|&(name, kind)| {
        let mut runnable = absolute(path)
            .filter_map(|folder| tools::locate_in(name, Some(folder), None))
            .filter(|program| fits(program));
        runnable.next().map(|path| Found { kind, path })
    })
}

fn freerdp(path: &[PathBuf], system: System) -> Option<Found> {
    use Kind::{FreeRdp2, FreeRdp3};
    // on a Mac the SDL client first: xfreerdp needs an X server there
    let names: [(&str, Kind); 4] = if system == System::MacOs {
        [
            ("sdl-freerdp3", FreeRdp3),
            ("sdl-freerdp", FreeRdp2),
            ("xfreerdp3", FreeRdp3),
            ("xfreerdp", FreeRdp2),
        ]
    } else {
        [
            ("xfreerdp3", FreeRdp3),
            ("sdl-freerdp3", FreeRdp3),
            ("xfreerdp", FreeRdp2),
            ("sdl-freerdp", FreeRdp2),
        ]
    };
    first(path, &names, unchangeable)
}

fn desktops_own(path: &[PathBuf], system: System) -> Option<Found> {
    match system {
        System::MacOs => ["Windows App.app", "Microsoft Remote Desktop.app"]
            .iter()
            .find_map(|app| {
                let found = absolute(path).map(|f| f.join(app)).find(|p| p.is_dir())?;
                Some(Found {
                    kind: Kind::WindowsApp,
                    path: found,
                })
            }),
        System::Kde => first(path, &[("krdc", Kind::Krdc)], |_| true),
        System::Gnome => first(
            path,
            &[
                ("gnome-connections", Kind::Connections),
                ("remmina", Kind::Remmina),
            ],
            |_| true,
        ),
    }
}

/// `address:port`, an IPv6 address in brackets.
fn host_and_port(server: &Server) -> String {
    let port = server.port.unwrap_or(PORT);
    match server.address.contains(':') {
        true => format!("[{}]:{port}", server.address),
        false => format!("{}:{port}", server.address),
    }
}

/// The arguments of FreeRDP 2 and 3 alike (tried with 2.11.7 and 3.15.0).
pub fn freerdp_command(
    _found: &Found,
    server: &Server,
    fingerprint_hex: &str,
) -> (Vec<String>, StdinPlan) {
    let mut args = vec![format!("/v:{}", host_and_port(server))];
    if let Some(user) = &server.user {
        args.push(format!("/u:{user}"));
    }
    // A fingerprint alone only adds a certificate: one that a CA of this computer signed, or
    // that FreeRDP's own list of known servers holds, would still pass. No certificate has this
    // name, so neither does; `deny` refuses the rest without asking.
    args.push(format!(
        "/cert:name:switchyard.invalid,deny,fingerprint:sha256:{fingerprint_hex}"
    ));
    let asks = server.auth == proto::AUTH_PASSWORD && server.user.is_some() && server.has_secret;
    if asks {
        // without `force` FreeRDP asks only during the connection, and `+auth-only` fails
        args.push("/from-stdin:force".into());
    }
    let stdin = StdinPlan {
        asks,
        ..StdinPlan::default()
    };
    (args, stdin)
}

/// `yard servers open`: the certificate check, then the program. The exit code.
pub fn open(ctx: &Ctx, session: &str, id: &str) -> i32 {
    let mut err = std::io::stderr();
    open_with(ctx, session, id, &Setup::from_env(), &mut err)
}

/// [`open`] with what it takes from this computer given.
pub fn open_with(ctx: &Ctx, session: &str, id: &str, setup: &Setup, err: &mut dyn Write) -> i32 {
    match opened(ctx, session, id, setup) {
        Ok(()) => 0,
        Err(sentence) => {
            let _ = writeln!(err, "yard: {sentence}");
            1
        }
    }
}

fn opened(ctx: &Ctx, session: &str, id: &str, setup: &Setup) -> Result<(), String> {
    // A rule of conduct for agents, not a barrier: a program can unset the variable.
    if setup.in_agent {
        return Err("Only the owner opens a desktop.".into());
    }
    let answer = rdp::ask_core(ctx, method::SERVERS_LIST, json!({"session_id": session}))
        .map_err(rdp::core_says)?;
    let list: Servers =
        serde_json::from_value(answer).map_err(|e| format!("bad response from Core: {e}"))?;
    let server = list
        .servers
        .into_iter()
        .find(|server| server.id == id)
        .ok_or("This agent has no such server any more.")?;
    let name = &server.name;
    if server.protocol != proto::PROTOCOL_RDP {
        return Err(format!("{name} is not an RDP server."));
    }
    if !rdp::fields_are_plain(&server) {
        return Err(format!(
            "{name} has an address or user name that is not one."
        ));
    }

    let port = server.port.unwrap_or(PORT);
    let shown = rdp::read_server(&server.address, port, setup.connect_limit)
        .map_err(|error| rdp::not_reached(&server.address, port, &error, setup.connect_limit))?;
    let attempt = Attempt::new(ctx, session, &server)?;
    let pin = match attempt.show(&shown.certificate)? {
        Certificate::Accepted(pin) => pin,
        Certificate::New => {
            return Err(format!(
                "The certificate of {name} is not accepted yet. Check it under Servers."
            ))
        }
        Certificate::Changed => {
            return Err(format!(
                "The certificate of {name} has changed. Check it under Servers."
            ))
        }
    };

    let logs_in = server.auth == proto::AUTH_PASSWORD && server.user.is_some() && server.has_secret;
    let freerdp = freerdp(&setup.trusted, setup.system);
    let own = desktops_own(&setup.folders, setup.system);
    // Without a password to give, a program has to ask for it: xfreerdp asks on a terminal,
    // which an app does not have. The desktop's own ask in a window, and so does sdl-freerdp.
    let asks_in_a_window = freerdp.as_ref().is_some_and(|found| {
        let name = found.path.file_name().and_then(OsStr::to_str);
        name.is_some_and(|name| name.starts_with("sdl-"))
    });
    match (freerdp, own) {
        (Some(found), own) if logs_in || (own.is_none() && asks_in_a_window) => {
            let (mut args, mut stdin) = freerdp_command(&found, &server, &pin);
            if logs_in {
                let secret = attempt.password().map_err(|e| {
                    format!("The password could not be read: {}", rdp::core_says(e))
                })?;
                stdin.fill(secret);
            }
            let desktop = Desktop {
                program: &found.path,
                input: stdin.bytes(),
                attempt: logs_in.then_some(&attempt),
                nla: shown.nla,
                setup,
                since: Instant::now(),
            };
            // the security the certificate was read with: never the old one without TLS
            args.push(if shown.nla { "/sec:nla" } else { "/sec:tls" }.into());
            // FreeRDP 2 tries a wrong password twice when it opens a desktop, and once when it
            // only logs in
            if logs_in && shown.nla && rdp::version(&found.path) != Some(3) {
                desktop.try_login_first(&args)?;
            }
            args.push("/dynamic-resolution".into());
            desktop.run(&args)
        }
        (_, Some(own)) => open_own(&own, &server, setup),
        (Some(_), None) => Err(format!(
            "xfreerdp cannot ask for a password without a terminal. Set \"Sign in with\" of \
             {name} to Password, with a user name."
        )),
        (None, None) => Err(format!(
            "No RDP program was found. Install FreeRDP: {}",
            match setup.system {
                System::MacOs => "brew install freerdp",
                _ => "sudo apt install freerdp3-x11 (or your system's FreeRDP package)",
            }
        )),
    }
}

const TEMP_REACHED: &str = "reached";

/// One FreeRDP that opens a desktop.
struct Desktop<'a> {
    program: &'a Path,
    input: Vec<u8>,
    /// With it FreeRDP got the password, and Core is told how the login went.
    attempt: Option<&'a Attempt<'a>>,
    nla: bool,
    setup: &'a Setup,
    /// When the password was fetched.
    since: Instant,
}

impl Desktop<'_> {
    fn tell(&self, outcome: &str, detail: &str) {
        if let Some(attempt) = self.attempt {
            attempt.report(outcome, detail);
        }
    }

    fn old(&self) -> bool {
        rdp::version(self.program) == Some(2)
    }

    /// The login alone. Anything but success is told and ends it here.
    fn try_login_first(&self, args: &[String]) -> Result<(), String> {
        let mut args = args.to_vec();
        args.push("+auth-only".into());
        let limit = self.setup.login_limit;
        let code = rdp::try_login(self.program, &args, &self.input, limit);
        let code = code.map_err(|e| self.cannot_start(e))?;
        match code.map(|code| rdp::login_of(code, || self.old())) {
            Some(Login::Works) => Ok(()),
            Some(Login::Refused) => Err(self.refused()),
            _ => {
                let sentence = match code {
                    Some(code) => format!("FreeRDP could not log in (code {code})."),
                    None => "FreeRDP did not finish the login.".into(),
                };
                self.tell(proto::OUTCOME_FAILED, &sentence);
                Err(sentence)
            }
        }
    }

    fn cannot_start(&self, error: std::io::Error) -> String {
        let sentence = format!("{} could not be started: {error}", self.program.display());
        self.tell(proto::OUTCOME_FAILED, &sentence);
        sentence
    }

    fn refused(&self) -> String {
        self.tell(proto::OUTCOME_REFUSED, "");
        "The server refused the password.".into()
    }

    /// Until the desktop ends. Core is told `ok` only when FreeRDP says that the desktop is
    /// there and the server asked for the login before it (NLA); without NLA it is `reached`.
    /// A desktop that says nothing for `line_limit` is `reached` too, and `ok` if it does later.
    fn run(&self, args: &[String]) -> Result<(), String> {
        let cannot = |e| self.cannot_start(e);
        // A terminal of its own for what it says: it writes each line at once there, and a
        // `yard` that is killed leaves the desktop open, where a closed pipe would end it.
        let (output, terminal) = terminal().map_err(cannot)?;
        let mut child = rdp::freerdp_program(self.program)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(terminal.try_clone().map_err(cannot)?)
            .stderr(terminal)
            .process_group(0)
            .spawn()
            .map_err(cannot)?;
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(&self.input);
        }
        let (tx, desktop) = mpsc::channel();
        watch(output, tx);

        let (mut shown, mut told) = (false, false);
        let status = loop {
            if let Some(status) = child.try_wait().map_err(cannot)? {
                break status;
            }
            if !shown && desktop.try_recv().is_ok() {
                shown = true;
                told = true;
                self.tell(self.reached_or_ok(), "");
            }
            if !told && self.since.elapsed() >= self.setup.line_limit {
                told = true;
                self.tell(TEMP_REACHED, "");
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        // the last lines may still be on their way
        if !shown && desktop.recv_timeout(Duration::from_millis(500)).is_ok() {
            shown = true;
            self.tell(self.reached_or_ok(), "");
        }
        let code = status.code().unwrap_or(-1);
        // Closed by the user, or ended by the server. With the line, so are 1, 4 and 145 (the
        // window was closed); without it they say that there was no desktop.
        let closed = matches!(code, 0 | 2 | 3 | 5 | 11 | 12)
            || (shown && matches!(code, 1 | 4 | 145));
        if closed {
            if !shown {
                self.tell(TEMP_REACHED, "");
            }
            return Ok(());
        }
        match rdp::login_of(code, || self.old()) {
            Login::Refused if self.attempt.is_some() && !(shown && self.nla) => Err(self.refused()),
            _ => {
                let sentence = format!("FreeRDP ended with code {code}.");
                // after an `ok` this changes nothing
                self.tell(proto::OUTCOME_FAILED, &sentence);
                Err(sentence)
            }
        }
    }

    fn reached_or_ok(&self) -> &'static str {
        match self.nla {
            true => proto::OUTCOME_OK,
            false => TEMP_REACHED,
        }
    }
}

/// A pseudo-terminal: the end that is read, and the end a program writes to.
fn terminal() -> std::io::Result<(File, OwnedFd)> {
    let (mut read, mut write) = (-1, -1);
    // SAFETY: openpty fills the two descriptors; no name, attributes or size are asked for.
    let opened = unsafe {
        libc::openpty(
            &mut read,
            &mut write,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    if opened != 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: both were just opened and belong to nothing else.
    let ends = unsafe { (File::from_raw_fd(read), OwnedFd::from_raw_fd(write)) };
    for fd in [read, write] {
        // SAFETY: an open descriptor. The program gets the writing end as its output only.
        unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) };
    }
    Ok(ends)
}

/// Says once that FreeRDP has a desktop: it writes this when the login is over.
fn watch(output: impl Read + Send + 'static, desktop: mpsc::Sender<()>) {
    std::thread::spawn(move || {
        let mut lines = BufReader::new(output);
        let mut line = Vec::new();
        // no line is kept, and none may grow without end
        while matches!((&mut lines).take(4096).read_until(b'\n', &mut line), Ok(n) if n > 0) {
            let text = String::from_utf8_lossy(&line);
            if text.contains("[com.freerdp.gdi]") && text.contains("framebuffer format") {
                let _ = desktop.send(());
            }
            line.clear();
        }
    });
}

/// For a link: everything but letters, digits, `.`, `_` and `-` as `%XX`.
fn encoded(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'.' | b'_' | b'-' => char::from(b).to_string(),
            b if b.is_ascii_alphanumeric() => char::from(b).to_string(),
            b => format!("%{b:02X}"),
        })
        .collect()
}

/// The desktop's own program: the address and the user, never a password.
fn open_own(found: &Found, server: &Server, setup: &Setup) -> Result<(), String> {
    if found.kind == Kind::WindowsApp {
        return open_file(found, server, setup);
    }
    let user = server.user.as_deref().map(encoded);
    let user = user.map(|user| format!("{user}@")).unwrap_or_default();
    // the zone of a link-local address is written %25 in a link
    let link = format!("rdp://{user}{}", host_and_port(server).replace('%', "%25"));
    let mut command = Command::new(&found.path);
    if found.kind == Kind::Remmina {
        command.arg("-c");
    }
    run(command.arg(link), &found.path)
}

fn run(command: &mut Command, program: &Path) -> Result<(), String> {
    let status = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|e| format!("{} could not be started: {e}", program.display()))?;
    match status.success() {
        true => Ok(()),
        false => Err(format!("{} ended with {status}.", program.display())),
    }
}

/// macOS: a `.rdp` file that only the owner can read, removed once the app has had time to read it.
fn open_file(found: &Found, server: &Server, setup: &Setup) -> Result<(), String> {
    let random = Attempt::random_name()?;
    let folder = setup.temp.join(format!("switchyard-rdp-{random}"));
    let file = folder.join("desktop.rdp");
    let mut text = format!("full address:s:{}\r\n", host_and_port(server));
    if let Some(user) = &server.user {
        text.push_str(&format!("username:s:{user}\r\n"));
    }
    let failed = |e| format!("The connection file could not be written: {e}");
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&folder)
        .map_err(failed)?;
    let written = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&file)
        .and_then(|mut f| f.write_all(text.as_bytes()));
    let opened = written.map_err(failed).and_then(|()| {
        let mut command = Command::new(&setup.opener);
        run(command.arg("-a").arg(&found.path).arg(&file), &setup.opener)
    });
    if opened.is_ok() {
        std::thread::sleep(setup.keep_file);
    }
    let _ = std::fs::remove_dir_all(&folder);
    opened
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_password_is_not_in_debug_output() {
        let mut plan = StdinPlan {
            asks: true,
            ..StdinPlan::default()
        };
        plan.fill("hunter2-secret".into());
        assert_eq!(plan.bytes(), b"hunter2-secret\n");
        let shown = format!("{plan:?} {plan:#?}");
        assert!(!shown.contains("hunter2"), "{shown}");
        assert!(shown.contains("redacted"));
    }

    #[test]
    fn an_ipv6_address_is_in_brackets() {
        let server: Server = serde_json::from_value(json!({"id": "s", "name": "n",
            "protocol": "rdp", "address": "fe80::1%eth0", "auth": "own", "has_secret": false,
            "host_key": {"state": "none"}, "state": "new", "revision": 1}))
        .unwrap();
        assert_eq!(host_and_port(&server), "[fe80::1%eth0]:3389");
    }
}
