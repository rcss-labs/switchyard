//! "Open": the RDP program of this computer, and what it is given.

use crate::commands::Ctx;
use crate::rdp::{self, Attempt, Certificate, Login, Setup, PORT};
use crate::tools;
use serde_json::json;
use std::ffi::OsStr;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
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

/// FreeRDP first, then the desktop's own, looked for in the folders of `path`.
pub fn programs(path: &[PathBuf], system: System) -> Option<Found> {
    freerdp(path, system).or_else(|| desktops_own(path, system))
}

fn absolute(path: &[PathBuf]) -> impl Iterator<Item = &PathBuf> {
    path.iter().filter(|folder| folder.is_absolute())
}

fn first(path: &[PathBuf], names: &[(&str, Kind)]) -> Option<Found> {
    names.iter().find_map(|&(name, kind)| {
        let mut runnable =
            absolute(path).filter_map(|folder| tools::locate_in(name, Some(folder), None));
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
    first(path, &names)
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
        System::Kde => first(path, &[("krdc", Kind::Krdc)]),
        System::Gnome => first(
            path,
            &[
                ("gnome-connections", Kind::Connections),
                ("remmina", Kind::Remmina),
            ],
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
    let freerdp = freerdp(&setup.folders, setup.system);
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
            // the security the certificate was read with: never the old one without TLS
            args.push(if shown.nla { "/sec:nla" } else { "/sec:tls" }.into());
            args.push("/dynamic-resolution".into());
            run_desktop(
                &found,
                &args,
                &stdin.bytes(),
                logs_in.then_some(&attempt),
                setup,
            )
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

/// FreeRDP with a desktop, until it ends. With `attempt` it got the password, and Core is told
/// how the login went: `ok` as soon as it is known to have worked, and once more at the end.
fn run_desktop(
    found: &Found,
    args: &[String],
    input: &[u8],
    attempt: Option<&Attempt>,
    setup: &Setup,
) -> Result<(), String> {
    let tell = |outcome: &str, detail: &str| {
        if let Some(attempt) = attempt {
            attempt.report(outcome, detail);
        }
    };
    let cannot = |e| {
        let sentence = format!("{} could not be started: {e}", found.path.display());
        tell(proto::OUTCOME_FAILED, &sentence);
        sentence
    };
    let mut child = Command::new(&found.path)
        .args(args)
        .stdin(Stdio::piped())
        // read for one line only: what it prints holds text of the server
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(cannot)?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(input);
    }
    let (tx, desktop) = mpsc::channel();
    watch(child.stdout.take(), tx.clone());
    watch(child.stderr.take(), tx);

    let started = Instant::now();
    let mut worked = false;
    let status = loop {
        if let Some(status) = child.try_wait().map_err(cannot)? {
            break status;
        }
        if !worked && (desktop.try_recv().is_ok() || started.elapsed() >= setup.settle) {
            worked = true;
            tell(proto::OUTCOME_OK, "");
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    // The line may be held back until the program ends.
    let shown = worked || desktop.recv_timeout(Duration::from_millis(500)).is_ok();
    let code = status.code().unwrap_or(-1);
    // closed by the user, or ended by the server; 1 is also "no display"
    let closed = matches!(code, 0..=5 | 11 | 12) && (code != 1 || setup.display);
    // 145: the window was closed, when there was a desktop to close
    if closed || (shown && code == 145) {
        tell(proto::OUTCOME_OK, "");
        return Ok(());
    }
    let sentence = format!("FreeRDP ended with code {code}.");
    match rdp::login_of(code, || rdp::version(&found.path) == Some(2)) {
        Login::Refused if attempt.is_some() && !shown => {
            tell(proto::OUTCOME_REFUSED, "");
            Err("The server refused the password.".into())
        }
        _ => {
            // after an `ok` this changes nothing
            tell(proto::OUTCOME_FAILED, &sentence);
            Err(sentence)
        }
    }
}

/// Says once that FreeRDP has a desktop: it writes this when the login is over.
fn watch(output: Option<impl Read + Send + 'static>, desktop: mpsc::Sender<()>) {
    let Some(output) = output else { return };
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
