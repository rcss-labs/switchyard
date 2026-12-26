//! RDP: the server's certificate, and the check an agent gets.
//!
//! The certificate is read by hand: an X.224 connection request that asks for TLS, a TLS 1.2
//! ClientHello, and the server's first flight, in which TLS 1.2 sends the certificate in the
//! clear. No TLS library: the Runner holds `yard` and is built without a C compiler. This only
//! says what the server *shows*. That it owns the certificate is proved by FreeRDP, which is
//! given that one certificate, before it sends a login.
//!
//! Everything read from the network is hostile.

use crate::client::{self, CallError};
use crate::commands::Ctx;
use crate::connect;
use crate::paths;
use crate::rdp_open::{self, System};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::ffi::OsStr;
use std::io::{Read, Write};
use std::net::{IpAddr, SocketAddr, TcpStream, ToSocketAddrs};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};
use switchyard_proto::{self as proto, error_code, method, Server};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RdpError {
    /// With the `detail` of `servers.result`; empty when there is none.
    Unreachable(String),
    NotRdp,
    Failed(String),
}

/// What a server showed before any login.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shown {
    pub certificate: Vec<u8>,
    /// It asks for the login before there is a desktop (NLA).
    pub nla: bool,
}

pub const PORT: u16 = 3389;
/// The most that is read from a server, all of it together.
const MOST_READ: usize = 64 * 1024;
/// The most a TLS record holds.
const MOST_RECORD: usize = 16 * 1024 + 2048;

const OLD_SECURITY: &str =
    "The server offers only the old RDP security, which has no certificate. Switch on TLS there.";
const NO_CERTIFICATE: &str = "The server ended the connection before it showed a certificate.";
const NONSENSE: &str = "The server's answer is no TLS handshake that can be read.";
const ONLY_TLS_13: &str =
    "The server speaks only TLS 1.3. Switchyard reads a certificate with TLS 1.2: switch that on \
     there.";

/// The server's certificate (DER), read without a login.
pub fn certificate(address: &str, port: u16, limit: Duration) -> Result<Vec<u8>, RdpError> {
    read_server(address, port, limit).map(|shown| shown.certificate)
}

/// The certificate, and whether the server has NLA. `limit` is for all of it.
pub fn read_server(address: &str, port: u16, limit: Duration) -> Result<Shown, RdpError> {
    let deadline = Instant::now() + limit;
    let mut wire = Wire {
        stream: connect(address, port, deadline)?,
        deadline,
        read: 0,
    };
    let nla = negotiate(&mut wire)?;
    wire.send(&client_hello(address)?)?;
    let certificate = certificate_of(&mut wire)?;
    Ok(Shown { certificate, nla })
}

fn unreachable(detail: &str) -> RdpError {
    RdpError::Unreachable(detail.into())
}

/// `None` when the time is over.
fn left(deadline: Instant) -> Option<Duration> {
    deadline
        .checked_duration_since(Instant::now())
        .filter(|left| !left.is_zero())
}

fn connect(address: &str, port: u16, deadline: Instant) -> Result<TcpStream, RdpError> {
    // The system's resolver has no time limit of its own.
    let (tx, rx) = mpsc::channel();
    let name = address.to_string();
    std::thread::spawn(move || {
        let found = (name.as_str(), port).to_socket_addrs();
        let _ = tx.send(found.map(Iterator::collect::<Vec<SocketAddr>>));
    });
    let addresses = match rx.recv_timeout(left(deadline).unwrap_or_default()) {
        Ok(Ok(addresses)) if !addresses.is_empty() => addresses,
        Ok(_) => return Err(unreachable(proto::DETAIL_NAME)),
        Err(_) => return Err(unreachable(proto::DETAIL_TIMEOUT)),
    };
    let mut detail = proto::DETAIL_TIMEOUT;
    for (tried, to) in addresses.iter().enumerate() {
        let Some(time) = left(deadline) else { break };
        // an address that swallows everything must leave time for the others
        match TcpStream::connect_timeout(to, time / (addresses.len() - tried) as u32) {
            Ok(stream) => return Ok(stream),
            Err(e) => {
                detail = match e.kind() {
                    std::io::ErrorKind::ConnectionRefused => proto::DETAIL_REFUSED,
                    std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock => {
                        proto::DETAIL_TIMEOUT
                    }
                    _ => "",
                }
            }
        }
    }
    Err(unreachable(detail))
}

/// Why a read did not bring what was asked for.
enum Stop {
    Time,
    /// The server closed or broke the connection, or sent more than 64 KB.
    End,
}

struct Wire {
    stream: TcpStream,
    deadline: Instant,
    read: usize,
}

impl Wire {
    fn send(&mut self, bytes: &[u8]) -> Result<(), RdpError> {
        let time = left(self.deadline).ok_or_else(|| unreachable(proto::DETAIL_TIMEOUT))?;
        self.stream
            .set_write_timeout(Some(time))
            .and_then(|()| self.stream.write_all(bytes))
            .map_err(|_| unreachable(""))
    }

    fn take(&mut self, count: usize) -> Result<Vec<u8>, Stop> {
        if self.read + count > MOST_READ {
            return Err(Stop::End);
        }
        let mut bytes = vec![0; count];
        let mut got = 0;
        while got < count {
            let time = left(self.deadline).ok_or(Stop::Time)?;
            self.stream
                .set_read_timeout(Some(time))
                .map_err(|_| Stop::End)?;
            match self.stream.read(&mut bytes[got..]) {
                Ok(0) => return Err(Stop::End),
                Ok(n) => got += n,
                Err(e) => match e.kind() {
                    std::io::ErrorKind::Interrupted => {}
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut => {
                        return Err(Stop::Time)
                    }
                    _ => return Err(Stop::End),
                },
            }
        }
        self.read += count;
        Ok(bytes)
    }
}

/// The X.224 connection request and its answer. Answers whether the server chose NLA.
fn negotiate(wire: &mut Wire) -> Result<bool, RdpError> {
    // TPKT, X.224 CR, RDP_NEG_REQ asking for TLS (1) and CredSSP (2)
    wire.send(&[3, 0, 0, 19, 14, 0xe0, 0, 0, 0, 0, 0, 1, 0, 8, 0, 3, 0, 0, 0])?;
    let not_rdp = |stop| match stop {
        Stop::Time => unreachable(proto::DETAIL_TIMEOUT),
        Stop::End => RdpError::NotRdp,
    };
    let header = wire.take(4).map_err(not_rdp)?;
    let length = usize::from(u16::from_be_bytes([header[2], header[3]]));
    if header[0] != 3 || !(11..=512).contains(&length) {
        return Err(RdpError::NotRdp);
    }
    let body = wire.take(length - 4).map_err(not_rdp)?;
    // X.224 CC: its length, its code, two references and a class
    if usize::from(body[0]) != body.len() - 1 || body[1] & 0xf0 != 0xd0 {
        return Err(RdpError::NotRdp);
    }
    let Some(&[kind, _, _, _, a, b, c, d]) = body.get(7..15) else {
        return Err(RdpError::Failed(OLD_SECURITY.into()));
    };
    match (kind, u32::from_le_bytes([a, b, c, d])) {
        (2, 1) => Ok(false),
        (2, 2 | 8) => Ok(true),
        (2, 0) => Err(RdpError::Failed(OLD_SECURITY.into())),
        (2 | 3, code) => Err(RdpError::Failed(format!(
            "The server does not accept a TLS connection (code {code})."
        ))),
        _ => Err(RdpError::NotRdp),
    }
}

fn random<const N: usize>() -> std::io::Result<[u8; N]> {
    let mut bytes = [0; N];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    Ok(bytes)
}

/// A list with its length in front, as TLS writes them.
fn with_u16_length(body: &[u8]) -> Vec<u8> {
    [&(body.len() as u16).to_be_bytes()[..], body].concat()
}

fn extension(kind: u16, body: &[u8]) -> Vec<u8> {
    [&kind.to_be_bytes()[..], &with_u16_length(body)].concat()
}

fn words(list: &[u16]) -> Vec<u8> {
    list.iter().flat_map(|w| w.to_be_bytes()).collect()
}

/// TLS 1.2 and nothing newer, so that the certificate comes in the clear.
fn client_hello(address: &str) -> Result<Vec<u8>, RdpError> {
    const SUITES: &[u16] = &[
        0xc02c, 0xc02b, 0xc030, 0xc02f, 0xcca9, 0xcca8, 0xc024, 0xc023, 0xc028, 0xc027, 0xc00a,
        0xc009, 0xc014, 0xc013, 0x009f, 0x009e, 0x009d, 0x009c, 0x003d, 0x003c, 0x0035, 0x002f,
    ];
    const GROUPS: &[u16] = &[0x001d, 0x0017, 0x0018, 0x0019];
    const SIGNATURES: &[u16] = &[
        0x0804, 0x0805, 0x0806, 0x0403, 0x0503, 0x0603, 0x0401, 0x0501, 0x0601, 0x0201, 0x0203,
    ];

    let mut extensions = Vec::new();
    // Server Name Indication, for names only, as FreeRDP sends it
    if address.parse::<IpAddr>().is_err() && !address.contains(':') {
        let name = [&[0][..], &with_u16_length(address.as_bytes())].concat();
        extensions.extend(extension(0, &with_u16_length(&name)));
    }
    extensions.extend(extension(10, &with_u16_length(&words(GROUPS))));
    extensions.extend(extension(11, &[1, 0]));
    extensions.extend(extension(13, &with_u16_length(&words(SIGNATURES))));
    extensions.extend(extension(0xff01, &[0]));

    let random: [u8; 32] =
        random().map_err(|e| RdpError::Failed(format!("No random numbers: {e}")))?;
    let mut hello = vec![3, 3];
    hello.extend(random);
    hello.push(0); // no session id
    hello.extend(with_u16_length(&words(SUITES)));
    hello.extend([1, 0]); // no compression
    hello.extend(with_u16_length(&extensions));

    let mut message = vec![1, 0];
    message.extend(with_u16_length(&hello));
    let mut record = vec![22, 3, 1];
    record.extend(with_u16_length(&message));
    Ok(record)
}

/// Reads the server's flight up to its certificate.
fn certificate_of(wire: &mut Wire) -> Result<Vec<u8>, RdpError> {
    let failed = |sentence: &str| RdpError::Failed(sentence.into());
    let stopped = |stop| match stop {
        Stop::Time => unreachable(proto::DETAIL_TIMEOUT),
        Stop::End => failed(NO_CERTIFICATE),
    };
    let mut handshake: Vec<u8> = Vec::new();
    let mut greeted = false;
    loop {
        let header = wire.take(5).map_err(stopped)?;
        let length = usize::from(u16::from_be_bytes([header[3], header[4]]));
        if header[1] != 3 || length == 0 || length > MOST_RECORD {
            return Err(failed(NONSENSE));
        }
        let body = wire.take(length).map_err(stopped)?;
        match header[0] {
            // handshake messages may span records, and share them
            22 => handshake.extend(body),
            // a warning, such as "unrecognized name": the handshake goes on
            21 if body.first() == Some(&1) => {}
            21 if body.get(1) == Some(&70) => return Err(failed(ONLY_TLS_13)),
            21 => {
                let alert = body.get(1).copied().unwrap_or_default();
                return Err(RdpError::Failed(format!(
                    "The server refused the TLS connection (alert {alert})."
                )));
            }
            _ => return Err(failed(NONSENSE)),
        }
        while let Some(&[kind, a, b, c]) = handshake.first_chunk::<4>() {
            let size = usize::from(a) << 16 | usize::from(b) << 8 | usize::from(c);
            if size > MOST_READ {
                return Err(failed(NONSENSE));
            }
            let Some(message) = handshake.get(4..4 + size) else {
                break;
            };
            match kind {
                2 if !greeted => greeted = true,
                11 if greeted => return first_certificate(message).ok_or_else(|| failed(NONSENSE)),
                _ => return Err(failed(NO_CERTIFICATE)),
            }
            handshake.drain(..4 + size);
        }
    }
}

/// The body of a Certificate message: a list of certificates, each with its length.
fn first_certificate(message: &[u8]) -> Option<Vec<u8>> {
    let length = |b: &[u8]| usize::from(b[0]) << 16 | usize::from(b[1]) << 8 | usize::from(b[2]);
    let (all, list) = message.split_at_checked(3)?;
    if length(all) != list.len() {
        return None;
    }
    let (first, rest) = list.split_at_checked(3)?;
    let certificate = rest.get(..length(first))?;
    // DER: a certificate is a SEQUENCE
    (certificate.first() == Some(&0x30)).then(|| certificate.to_vec())
}

/// What a check or an "Open" needs of this computer.
#[derive(Debug, Clone)]
pub struct Setup {
    /// Where FreeRDP, which is given the password, is looked for: never the `PATH`.
    pub trusted: Vec<PathBuf>,
    /// Where the desktop's own programs are looked for.
    pub folders: Vec<PathBuf>,
    /// This `yard` runs for an agent (`SWITCHYARD_SESSION_ID` is set).
    pub in_agent: bool,
    pub system: System,
    /// macOS: what opens a `.rdp` file with an application.
    pub opener: PathBuf,
    /// Where the folder for a `.rdp` file is made.
    pub temp: PathBuf,
    /// How long a `.rdp` file stays.
    pub keep_file: Duration,
    /// There is a display to draw on.
    pub display: bool,
    pub login_limit: Duration,
    /// How long a desktop may go on without saying that it is there before Core is told.
    pub line_limit: Duration,
    pub connect_limit: Duration,
}

impl Setup {
    pub fn from_env() -> Self {
        let set = |name| std::env::var_os(name).filter(|v| !v.is_empty());
        let system = System::current();
        let home = set("HOME").map(PathBuf::from);
        Self {
            trusted: rdp_open::freerdp_folders(system),
            in_agent: set("SWITCHYARD_SESSION_ID").is_some(),
            folders: rdp_open::search_folders(set("PATH").as_deref(), home.as_deref(), system),
            system,
            opener: "/usr/bin/open".into(),
            temp: set("XDG_RUNTIME_DIR").map_or_else(std::env::temp_dir, PathBuf::from),
            keep_file: Duration::from_secs(60),
            display: set("DISPLAY").is_some() || set("WAYLAND_DISPLAY").is_some(),
            // with the certificate's 10 seconds, inside the 30 of a try
            login_limit: Duration::from_secs(15),
            // inside the 60 seconds after which Core counts a login as never finished
            line_limit: Duration::from_secs(45),
            connect_limit: Duration::from_secs(10),
        }
    }
}

/// A server's fields as they may stand in an argument, whatever Core answered.
pub(crate) fn fields_are_plain(server: &Server) -> bool {
    proto::address_problem(&server.address).is_none()
        && server.port != Some(0)
        && server
            .user
            .as_deref()
            .is_none_or(|user| proto::user_ok(proto::PROTOCOL_RDP, user))
}

/// Why a question to Core was not answered, in words for the user.
pub(crate) fn core_says(error: CallError) -> String {
    match error {
        CallError::Rpc(e) if e.code == error_code::METHOD_NOT_FOUND => {
            "Update Switchyard on this computer to use servers.".into()
        }
        CallError::Rpc(e) => e.message,
        other => other.to_string(),
    }
}

pub(crate) fn ask_core(ctx: &Ctx, method: &str, params: Value) -> Result<Value, CallError> {
    // For the password Core waits up to 20 seconds for its key store.
    let limit = Duration::from_secs(if method == method::SERVERS_SECRET {
        30
    } else {
        10
    });
    client::call(&ctx.socket, method, params, limit, 1 << 20)
}

/// One check or one "Open" of a server. Core gives the password once for its `attempt`, and only
/// after the accepted certificate was shown in it.
pub(crate) struct Attempt<'a> {
    ctx: &'a Ctx,
    session: &'a str,
    server: &'a Server,
    /// 32 hex digits of its own.
    attempt: String,
}

/// Whether the certificate that was shown to Core is the accepted one.
pub(crate) enum Certificate {
    /// With its SHA-256 in hex pairs.
    Accepted(String),
    New,
    Changed,
}

impl<'a> Attempt<'a> {
    pub(crate) fn new(ctx: &'a Ctx, session: &'a str, server: &'a Server) -> Result<Self, String> {
        Ok(Self {
            ctx,
            session,
            server,
            attempt: Self::random_name()?,
        })
    }

    /// 32 hex digits that nobody can guess.
    pub(crate) fn random_name() -> Result<String, String> {
        let bytes: [u8; 16] = random().map_err(|e| format!("No random numbers: {e}"))?;
        Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
    }

    /// `servers.host_key`: what the server showed, and whether it is the accepted one.
    pub(crate) fn show(&self, certificate: &[u8]) -> Result<Certificate, String> {
        let key = STANDARD.encode(certificate);
        let answer = ask_core(
            self.ctx,
            method::SERVERS_HOST_KEY,
            json!({"session_id": self.session, "id": self.server.id, "attempt": self.attempt,
                "revision": self.server.revision, "asked": self.server.address, "key_type": proto::KEY_TYPE_X509, "key": key}),
        )
        .map_err(core_says)?;
        let lines: Vec<&str> = answer["lines"]
            .as_array()
            .map(|lines| lines.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        // "ASKED x509 KEY"
        let shown = [proto::KEY_TYPE_X509, key.as_str()];
        let accepted = lines
            .iter()
            .any(|line| line.split_whitespace().skip(1).eq(shown));
        Ok(match (accepted, lines.is_empty()) {
            (true, _) => {
                let digest = Sha256::digest(certificate);
                let pairs: Vec<String> = digest.iter().map(|b| format!("{b:02x}")).collect();
                Certificate::Accepted(pairs.join(":"))
            }
            (false, true) => Certificate::New,
            (false, false) => Certificate::Changed,
        })
    }

    /// `servers.secret`: the stored password.
    pub(crate) fn password(&self) -> Result<String, CallError> {
        let mut answer = ask_core(
            self.ctx,
            method::SERVERS_SECRET,
            json!({"session_id": self.session, "id": self.server.id, "attempt": self.attempt,
                "revision": self.server.revision, "prompt": "rdp"}),
        )?;
        match answer["secret"].take() {
            Value::String(secret) => Ok(secret),
            // without the answer itself in the text
            _ => Err(CallError::Protocol("no secret in the answer".into())),
        }
    }

    /// `servers.result`. A Core that cannot be told changes nothing for the caller.
    pub(crate) fn report(&self, outcome: &str, detail: &str) {
        let mut params = json!({"session_id": self.session, "id": self.server.id,
            "attempt": self.attempt, "revision": self.server.revision, "outcome": outcome});
        if !detail.is_empty() {
            params["detail"] = detail.into();
        }
        let _ = ask_core(self.ctx, method::SERVERS_RESULT, params);
    }
}

/// The sentence for a server whose certificate could not be read.
pub(crate) fn not_reached(address: &str, port: u16, error: &RdpError, limit: Duration) -> String {
    match error {
        RdpError::Unreachable(detail) => match detail.as_str() {
            proto::DETAIL_REFUSED => {
                format!("Could not reach {address}: nothing answers on port {port}.")
            }
            proto::DETAIL_TIMEOUT => {
                let seconds = limit.as_secs();
                format!("Could not reach {address}: no answer in {seconds} seconds.")
            }
            proto::DETAIL_NAME => format!("Could not reach {address}: the name was not found."),
            _ => format!("Could not reach {address}."),
        },
        RdpError::NotRdp => format!("Port {port} of {address} does not speak RDP."),
        RdpError::Failed(sentence) => sentence.clone(),
    }
}

/// What FreeRDP's exit code says of a login.
pub(crate) enum Login {
    Works,
    Refused,
    /// With the `detail` of `servers.result`.
    Unreachable(&'static str),
    Failed,
}

/// The codes of `xfreerdp.h`, the same in versions 2 and 3. `old` asks whether it is version 2.
pub(crate) fn login_of(code: i32, old: impl Fn() -> bool) -> Login {
    match code {
        0 => Login::Works,
        // authentication, logon, locked, expired, to be changed, disabled, revoked, wrong,
        // denied, restricted, not granted, missing
        132 | 134 | 135 | 148 | 149 | 151..=159 => Login::Refused,
        139 | 140 => Login::Unreachable(proto::DETAIL_NAME),
        141 => Login::Unreachable(""),
        // FreeRDP 2 can end so on a wrong password. The server has just answered, so this is
        // taken as a refusal rather than tried again until the account is locked.
        131 | 147 if old() => Login::Refused,
        _ => Login::Failed,
    }
}

/// What would change where FreeRDP sends the password, what it writes of it, or what code runs
/// inside it.
fn unwanted(variable: &OsStr) -> bool {
    let name = variable.to_string_lossy();
    [
        "FREERDP_ASKPASS",
        "LD_PRELOAD",
        "LD_LIBRARY_PATH",
        "OPENSSL_CONF",
    ]
    .contains(&&*name)
        || name.starts_with("WLOG_")
        || name.starts_with("DYLD_")
        || ["http_proxy", "https_proxy", "all_proxy"]
            .iter()
            .any(|proxy| name.eq_ignore_ascii_case(proxy))
}

/// FreeRDP with the environment of `yard`, less what is [`unwanted`].
pub(crate) fn freerdp_program(program: &Path) -> Command {
    let mut command = Command::new(program);
    for (name, _) in std::env::vars_os().filter(|(name, _)| unwanted(name)) {
        command.env_remove(name);
    }
    command
}

/// The exit code, or `None` when the program did not end within `limit` and was ended.
fn wait(child: &mut Child, limit: Duration) -> Option<i32> {
    let deadline = Instant::now() + limit;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Some(status.code().unwrap_or(-1)),
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

/// The main version FreeRDP says it has. FreeRDP 2 says nothing without a display.
pub(crate) fn version(program: &Path) -> Option<u32> {
    let mut child = freerdp_program(program)
        .arg("/version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    // a few lines fit into the pipe, so it can end before they are read
    wait(&mut child, Duration::from_secs(5))?;
    let mut said = [0; 512];
    let count = child.stdout.take()?.read(&mut said).ok()?;
    let said = String::from_utf8_lossy(&said[..count]).into_owned();
    let (_, after) = said.split_once("FreeRDP version ")?;
    after.split('.').next()?.parse().ok()
}

/// A login try: FreeRDP with `input` on its standard input. It ends with `yard`, also when
/// `yard` is killed. `Ok(None)`: it did not end within `limit`.
pub(crate) fn try_login(
    program: &Path,
    args: &[String],
    input: &[u8],
    limit: Duration,
) -> std::io::Result<Option<i32>> {
    let mut command = freerdp_program(program);
    command
        .args(args)
        .stdin(Stdio::piped())
        // what it prints holds text of the server
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0);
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
    let mut child = command.spawn()?;
    let supervisor = connect::supervise(-(child.id() as libc::pid_t)).ok();
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(input);
    }
    let code = wait(&mut child, limit);
    connect::dismiss(supervisor);
    Ok(code)
}

/// What `yard connect NAME` does for an RDP server.
pub fn check(ctx: &Ctx, server: &Server) -> i32 {
    let (mut out, mut err) = (std::io::stdout(), std::io::stderr());
    check_with(ctx, server, &Setup::from_env(), &mut out, &mut err)
}

/// [`check`] with what it takes from this computer given.
pub fn check_with(
    ctx: &Ctx,
    server: &Server,
    setup: &Setup,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    match checked(ctx, server, setup) {
        Ok(sentence) => {
            let _ = writeln!(out, "{sentence}");
            0
        }
        Err(sentence) => {
            let _ = writeln!(err, "yard connect: {sentence}");
            255
        }
    }
}

/// The sentence for stdout, or the one that follows `yard connect: `.
fn checked(ctx: &Ctx, server: &Server, setup: &Setup) -> Result<String, String> {
    let name = &server.name;
    if !fields_are_plain(server) {
        return Err(format!(
            "{name} has an address or user name that is not one."
        ));
    }
    let session = paths::session_id(ctx.session.clone())
        .ok_or("no session id: pass --session or set SWITCHYARD_SESSION_ID")?;
    let attempt = Attempt::new(ctx, &session, server)?;
    let port = server.port.unwrap_or(PORT);

    let shown = match read_server(&server.address, port, setup.connect_limit) {
        Ok(shown) => shown,
        Err(error) => {
            let sentence = not_reached(&server.address, port, &error, setup.connect_limit);
            match &error {
                RdpError::Unreachable(detail) => attempt.report(proto::OUTCOME_UNREACHABLE, detail),
                _ => attempt.report(proto::OUTCOME_FAILED, &sentence),
            }
            return Err(format!("{name}: {sentence}"));
        }
    };
    let pin = match attempt.show(&shown.certificate)? {
        Certificate::Accepted(pin) => pin,
        other => {
            attempt.report(proto::OUTCOME_HOST_KEY, "");
            let why = match other {
                Certificate::Changed => "its key has changed.",
                _ => "its key has to be accepted in Switchyard.",
            };
            return Err(format!("{name} needs the user: {why} Wait for the user."));
        }
    };

    let not_tried = |why: &str| {
        attempt.report(proto::OUTCOME_REACHED, "");
        Ok(format!(
            "{name} answers over RDP. The login was not tried: {why}."
        ))
    };
    if server.auth != proto::AUTH_PASSWORD {
        return not_tried("the RDP program asks for the password");
    }
    if !shown.nla {
        return not_tried("the server has no login before the desktop");
    }
    let Some(found) = rdp_open::programs(&setup.trusted, &[], setup.system) else {
        return not_tried("there is no FreeRDP on this computer");
    };
    if server.user.is_none() {
        return not_tried("no user name is set");
    }
    if !server.has_secret {
        return not_tried("no password is saved");
    }

    // asked before the password is: a login that cannot be tried is given none
    if !setup.display && version(&found.path) != Some(3) {
        return not_tried("this FreeRDP needs a display, and there is none here");
    }
    let Ok(secret) = attempt.password() else {
        // as `ssh` ends when it gets no password: Core knows why, and holds nothing back
        attempt.report(proto::OUTCOME_REFUSED, "");
        return Err("Switchyard could not read the login. Tell the user.".into());
    };
    let (mut args, mut stdin) = rdp_open::freerdp_command(&found, server, &pin);
    stdin.fill(secret);
    // /sec:nla: the password never goes to a server that would take it another way
    args.extend(["+auth-only".into(), "/sec:nla".into()]);
    let limit = setup.login_limit;
    let failed = |sentence: String| {
        attempt.report(proto::OUTCOME_FAILED, &sentence);
        Err(format!("{name}: {sentence}"))
    };
    let code = match try_login(&found.path, &args, &stdin.bytes(), limit) {
        Ok(Some(code)) => code,
        Ok(None) => {
            let seconds = limit.as_secs();
            return failed(format!("FreeRDP did not finish in {seconds} seconds."));
        }
        Err(e) => return failed(format!("FreeRDP could not be started: {e}")),
    };
    match login_of(code, || version(&found.path) == Some(2)) {
        Login::Works => {
            attempt.report(proto::OUTCOME_OK, "");
            Ok(format!(
                "{name} answers over RDP and the login works. It shows a desktop and takes no \
                 commands; ask the user to open it."
            ))
        }
        Login::Refused => {
            attempt.report(proto::OUTCOME_REFUSED, "");
            Err(format!(
                "{name} needs the user: the server refused the login. Wait for the user."
            ))
        }
        Login::Unreachable(detail) => {
            attempt.report(proto::OUTCOME_UNREACHABLE, detail);
            let error = unreachable(detail);
            let sentence = not_reached(&server.address, port, &error, limit);
            Err(format!("{name}: {sentence}"))
        }
        Login::Failed => failed(format!("FreeRDP could not log in (code {code}).")),
    }
}

/// The sentence for `yard connect NAME -- COMMAND` on an RDP server.
pub fn takes_no_command(server: &Server) -> String {
    format!(
        "{} is an RDP server: it shows a desktop and takes no commands. Ask the user to open it, \
         or to add the machine as an SSH server.",
        server.name
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn freerdp_gets_no_proxy_no_askpass_and_no_log_settings() {
        for name in [
            "FREERDP_ASKPASS",
            "WLOG_LEVEL",
            "WLOG_APPENDER",
            "http_proxy",
            "HTTPS_PROXY",
            "all_proxy",
            "ALL_PROXY",
            "LD_PRELOAD",
            "LD_LIBRARY_PATH",
            "DYLD_INSERT_LIBRARIES",
            "DYLD_LIBRARY_PATH",
            "OPENSSL_CONF",
        ] {
            assert!(unwanted(OsStr::new(name)), "{name}");
        }
        for name in ["PATH", "HOME", "DISPLAY", "XAUTHORITY", "no_proxy", "LANG"] {
            assert!(!unwanted(OsStr::new(name)), "{name}");
        }
    }
}
