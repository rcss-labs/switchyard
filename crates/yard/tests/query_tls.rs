//! TLS to a database and the way through a server, against a TLS server of the same library in
//! the test, and a stand-in `ssh` (tests/fixtures/fake-ssh-forward.sh). The certificates are
//! made by tests/fixtures/tls/make.sh.

use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::server::{ClientHello, ResolvesServerCert};
use rustls::sign::CertifiedKey;
use rustls::{ServerConfig, ServerConnection, SupportedProtocolVersion};
use serde_json::{json, Value};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, Once};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use switchyard_proto::{Server, Servers};
use yard::commands::{Ctx, Failure};
use yard::connect::{forward_command, ssh_command};
use yard::query::through;
use yard::query::tls::{self, Shown, Start, TlsFailed, Trust};
use yard::query::transport::{self, NotReached, Stream};

const ATTEMPT: &str = "0123456789abcdef0123456789abcdef";
const LIMIT: Duration = Duration::from_secs(10);

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

fn cert(name: &str) -> CertificateDer<'static> {
    CertificateDer::from_pem_file(fixtures().join(format!("tls/{name}.pem"))).unwrap()
}

fn authority(name: &str) -> Trust {
    Trust::Authority(vec![cert(name).to_vec()])
}

// ---------------------------------------------------------------- the server

#[derive(Debug)]
struct Fixed(Arc<CertifiedKey>);
impl ResolvesServerCert for Fixed {
    fn resolve(&self, _: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        Some(self.0.clone())
    }
}

static TLS12: &[&SupportedProtocolVersion] = &[&rustls::version::TLS12];
static TLS13: &[&SupportedProtocolVersion] = &[&rustls::version::TLS13];

/// What the server got of the client after the handshake, which it answers with `ok`; `None`
/// when the handshake did not finish, so that nothing of the client's could be read.
type Got = JoinHandle<Option<Vec<u8>>>;

fn serve(
    certificate: &str,
    key: &str,
    versions: &'static [&'static SupportedProtocolVersion],
    ssl_answer: Option<&'static [u8]>,
) -> (u16, Got) {
    let provider = Arc::new(rustls_graviola::default_provider());
    let key = PrivateKeyDer::from_pem_file(fixtures().join(format!("tls/{key}.key"))).unwrap();
    let key = provider.key_provider.load_private_key(key).unwrap();
    let certified = CertifiedKey::new(vec![cert(certificate)], key);
    let config = ServerConfig::builder_with_provider(provider)
        .with_protocol_versions(versions)
        .unwrap()
        .with_no_client_auth()
        .with_cert_resolver(Arc::new(Fixed(Arc::new(certified))));
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let got = std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        socket.set_read_timeout(Some(LIMIT)).unwrap();
        if let Some(answer) = ssl_answer {
            let mut asked = [0u8; 8];
            socket.read_exact(&mut asked).unwrap();
            assert_eq!(asked, [0, 0, 0, 8, 4, 210, 22, 47]);
            socket.write_all(answer).unwrap();
        }
        let mut connection = ServerConnection::new(Arc::new(config)).unwrap();
        while connection.is_handshaking() {
            if connection.complete_io(&mut socket).is_err() {
                return None;
            }
        }
        let mut got = Vec::new();
        let mut stream = rustls::Stream::new(&mut connection, &mut socket);
        let mut buffer = [0u8; 4096];
        while let Ok(n @ 1..) = stream.read(&mut buffer) {
            got.extend_from_slice(&buffer[..n]);
            stream.write_all(b"ok").unwrap();
        }
        Some(got)
    });
    (port, got)
}

fn server(certificate: &str) -> (u16, Got) {
    serve(certificate, certificate, rustls::ALL_VERSIONS, None)
}

fn dial(port: u16) -> Box<dyn Stream> {
    transport::direct("127.0.0.1", port, LIMIT).unwrap().0
}

/// What came of `tls::connect`, and what `show` was handed.
type Connected = (Result<Box<dyn Stream>, TlsFailed>, Vec<Vec<u8>>);

fn connect(
    stream: Box<dyn Stream>,
    name: &str,
    trust: Trust,
    start: Start,
    says: Shown,
) -> Connected {
    let mut shown = Vec::new();
    let result = tls::connect(stream, name, trust, start, &mut |leaf| {
        shown.push(leaf.to_vec());
        Ok(says)
    });
    (result, shown)
}

fn login(stream: &mut Box<dyn Stream>) {
    stream.write_all(b"LOGIN").unwrap();
    stream.flush().unwrap();
    let mut answer = [0u8; 2];
    stream.read_exact(&mut answer).unwrap();
    assert_eq!(&answer, b"ok");
}

/// The handshake fails, at the server too, and `show` is not asked.
fn fails(certificate: &str, key: &str, name: &str, trust: Trust) -> TlsFailed {
    let (port, got) = serve(certificate, key, rustls::ALL_VERSIONS, None);
    let (result, shown) = connect(dial(port), name, trust, Start::Direct, Shown::Accepted);
    assert!(shown.is_empty());
    let failed = match result {
        Ok(_) => panic!("{certificate} passed"),
        Err(failed) => failed,
    };
    assert_eq!(got.join().unwrap(), None);
    failed
}

fn passes(certificate: &str, name: &str, trust: Trust) {
    let (port, got) = server(certificate);
    let (result, shown) = connect(dial(port), name, trust, Start::Direct, Shown::Accepted);
    assert_eq!(shown, [cert(certificate).to_vec()]);
    let mut stream = result.unwrap_or_else(|e| panic!("{certificate}: {e:?}"));
    login(&mut stream);
    drop(stream);
    assert_eq!(got.join().unwrap().unwrap(), b"LOGIN");
}

// ---------------------------------------------------------------- certificates

#[test]
fn a_chain_under_the_given_authority_passes() {
    passes("rsa-leaf", "db.test", authority("rsa-root"));
    passes("ec-leaf", "db.test", authority("ec-root"));
}

#[test]
fn under_another_authority_it_fails() {
    let failed = fails("rsa-leaf", "rsa-leaf", "db.test", authority("other-root"));
    assert!(matches!(failed, TlsFailed::UnknownAuthority), "{failed:?}");
    // The public roots know nothing of the test's.
    let failed = fails("rsa-leaf", "rsa-leaf", "db.test", Trust::Public);
    assert!(matches!(failed, TlsFailed::UnknownAuthority), "{failed:?}");
}

#[test]
fn a_wrong_name_fails() {
    let failed = fails("rsa-leaf", "rsa-leaf", "other.test", authority("rsa-root"));
    assert!(matches!(failed, TlsFailed::WrongName), "{failed:?}");
    let failed = fails("rsa-leaf", "rsa-leaf", "127.0.0.2", authority("rsa-root"));
    assert!(matches!(failed, TlsFailed::WrongName), "{failed:?}");
}

#[test]
fn an_expired_certificate_fails() {
    let failed = fails(
        "expired-leaf",
        "expired-leaf",
        "db.test",
        authority("rsa-root"),
    );
    assert!(matches!(failed, TlsFailed::Expired), "{failed:?}");
}

#[test]
fn an_authority_as_the_servers_certificate_is_told_apart() {
    let failed = fails("self", "self", "db.test", authority("self"));
    assert!(matches!(failed, TlsFailed::CaUsedAsEndEntity), "{failed:?}");
    passes("self", "db.test", Trust::Pinned);
}

/// A stranger's certificate that says it is an authority is not one to accept as it is.
#[test]
fn a_strangers_authority_certificate_is_an_unknown_authority() {
    for trust in [authority("other-root"), Trust::Public] {
        let failed = fails("self", "self", "db.test", trust);
        assert!(matches!(failed, TlsFailed::UnknownAuthority), "{failed:?}");
    }
}

#[test]
fn an_authority_of_the_same_name_with_another_key_is_unknown() {
    let failed = fails("rsa-leaf", "rsa-leaf", "db.test", authority("renewed-root"));
    assert!(matches!(failed, TlsFailed::UnknownAuthority), "{failed:?}");
}

#[test]
fn an_ip_address_is_verified_as_one() {
    passes("rsa-leaf", "127.0.0.1", authority("rsa-root"));
    passes("rsa-leaf", "::1", authority("rsa-root"));
}

#[test]
fn nothing_of_ours_is_sent_before_show_says_accepted() {
    for says in [Shown::New, Shown::Changed] {
        let (port, got) = server("rsa-leaf");
        let (result, _) = connect(
            dial(port),
            "db.test",
            authority("rsa-root"),
            Start::Direct,
            says,
        );
        match result {
            Err(TlsFailed::NotAccepted(said)) => assert_eq!(said, says),
            _ => panic!("{says:?} gave a stream"),
        }
        assert_eq!(got.join().unwrap().unwrap(), b"");
    }
    let (port, got) = server("rsa-leaf");
    let result = tls::connect(
        dial(port),
        "db.test",
        Trust::Pinned,
        Start::Direct,
        &mut |_| Err(Failure::new("Core is gone")),
    );
    match result {
        Err(TlsFailed::NotShown(failure)) => assert_eq!(failure.message, "Core is gone"),
        _ => panic!("a stream without Core's word"),
    }
    assert_eq!(got.join().unwrap().unwrap(), b"");
}

#[test]
fn pinned_hands_over_the_leaf_and_needs_the_key() {
    // Any certificate is handed over: expired, unknown, or for another name.
    passes("expired-leaf", "other.test", Trust::Pinned);
    // Another key of the same kind, so that only the signature itself can tell. Each version
    // of TLS has a check of its own.
    for versions in [TLS12, TLS13] {
        let (port, got) = serve("rsa-leaf", "other-root", versions, None);
        let (result, shown) = connect(
            dial(port),
            "db.test",
            Trust::Pinned,
            Start::Direct,
            Shown::Accepted,
        );
        assert!(shown.is_empty());
        assert!(matches!(result, Err(TlsFailed::Handshake)));
        assert_eq!(got.join().unwrap(), None);
    }
}

/// How the handshake with a server ends that does `then` with the connection.
fn handshake_with(start: Start, then: fn(TcpStream)) -> TlsFailed {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || then(listener.accept().unwrap().0));
    let (stream, patience) = transport::direct("127.0.0.1", port, LIMIT).unwrap();
    patience.set(Duration::from_millis(200));
    let (result, _) = connect(stream, "db.test", Trust::Pinned, start, Shown::Accepted);
    server.join().unwrap();
    match result {
        Ok(_) => panic!("a stream"),
        Err(failed) => failed,
    }
}

#[test]
fn a_timeout_and_an_end_in_the_handshake_are_told_apart() {
    for start in [Start::Direct, Start::Postgres] {
        let failed = handshake_with(start, |socket| {
            std::thread::sleep(Duration::from_millis(600));
            drop(socket);
        });
        assert!(
            matches!(failed, TlsFailed::Timeout),
            "{start:?}: {failed:?}"
        );
        let failed = handshake_with(start, |mut socket| {
            // What the client says first is read, or the close would be a reset.
            let _ = socket.read(&mut [0u8; 4096]);
        });
        assert!(matches!(failed, TlsFailed::Closed), "{start:?}: {failed:?}");
    }
}

#[test]
fn tls_12_and_13_both_work() {
    for versions in [TLS12, TLS13] {
        for trust in [authority("rsa-root"), Trust::Pinned] {
            let (port, got) = serve("rsa-leaf", "rsa-leaf", versions, None);
            let (result, _) = connect(dial(port), "db.test", trust, Start::Direct, Shown::Accepted);
            let mut stream = result.unwrap_or_else(|e| panic!("{e:?}"));
            login(&mut stream);
            drop(stream);
            assert_eq!(got.join().unwrap().unwrap(), b"LOGIN");
        }
    }
}

// ---------------------------------------------------------------- Postgres

#[test]
fn postgres_is_asked_for_tls_first() {
    let (port, got) = serve("rsa-leaf", "rsa-leaf", rustls::ALL_VERSIONS, Some(b"S"));
    let (result, _) = connect(
        dial(port),
        "db.test",
        authority("rsa-root"),
        Start::Postgres,
        Shown::Accepted,
    );
    let mut stream = result.unwrap_or_else(|e| panic!("{e:?}"));
    login(&mut stream);
    drop(stream);
    assert_eq!(got.join().unwrap().unwrap(), b"LOGIN");
}

/// What the client sends to a Postgres that answers `answer`.
fn answered(answer: &'static [u8]) -> (TlsFailed, Vec<u8>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        let mut asked = [0u8; 8];
        socket.read_exact(&mut asked).unwrap();
        socket.write_all(answer).unwrap();
        let mut more = Vec::new();
        let _ = socket.read_to_end(&mut more);
        more
    });
    let (result, shown) = connect(
        dial(port),
        "db.test",
        Trust::Pinned,
        Start::Postgres,
        Shown::Accepted,
    );
    assert!(shown.is_empty());
    let failed = match result {
        Ok(_) => panic!("a stream"),
        Err(failed) => failed,
    };
    (failed, server.join().unwrap())
}

#[test]
fn postgres_that_offers_no_tls_is_said() {
    let (failed, more) = answered(b"N");
    assert!(matches!(failed, TlsFailed::NotOffered), "{failed:?}");
    assert_eq!(more, b"");
}

#[test]
fn bytes_after_the_s_are_refused() {
    let (failed, more) = answered(b"Sinjected");
    assert!(matches!(failed, TlsFailed::Handshake), "{failed:?}");
    assert_eq!(more, b"", "no handshake is begun");
}

// ---------------------------------------------------------------- timeouts

#[test]
fn a_read_that_waits_too_long_times_out_and_the_next_one_goes_on() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        std::thread::sleep(Duration::from_millis(600));
        socket.write_all(b"late").unwrap();
        socket
    });
    let (mut stream, patience) = transport::direct("127.0.0.1", port, LIMIT).unwrap();
    patience.set(Duration::from_millis(100));
    let mut answer = [0u8; 4];
    let began = Instant::now();
    let error = stream.read(&mut answer).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::TimedOut);
    assert!(began.elapsed() < Duration::from_millis(500));
    patience.set(LIMIT);
    stream.read_exact(&mut answer).unwrap();
    assert_eq!(&answer, b"late");
    drop(server.join().unwrap());
}

#[test]
fn a_write_nobody_reads_times_out() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (mut stream, patience) = transport::direct("127.0.0.1", port, LIMIT).unwrap();
    let _accepted = listener.accept().unwrap();
    patience.set(Duration::from_millis(200));
    let error = stream.write_all(&vec![7u8; 64 << 20]).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::TimedOut);
}

#[test]
fn a_port_and_a_name_that_are_not_there_are_told_apart() {
    let why = |address, port| {
        transport::direct(address, port, LIMIT)
            .map(|_| ())
            .unwrap_err()
    };
    assert_eq!(why("127.0.0.1", 1), NotReached::Refused);
    assert_eq!(why("no-such-name.invalid", 5432), NotReached::Name);
}

/// Gives a few bytes at a time and times out before each of them, as a slow connection does.
struct Trickle {
    inner: TcpStream,
    ready: bool,
}

impl Read for Trickle {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.ready = !self.ready;
        if !self.ready {
            return Err(io::ErrorKind::TimedOut.into());
        }
        let few = buffer.len().min(7);
        self.inner.read(&mut buffer[..few])
    }
}

impl Write for Trickle {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.inner.write(bytes)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

#[test]
fn a_timeout_in_the_middle_of_a_tls_record_loses_nothing() {
    let (port, got) = server("rsa-leaf");
    // The handshake without timeouts, the answer with them.
    struct Later(Trickle, Arc<std::sync::atomic::AtomicBool>);
    impl Read for Later {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            if self.1.load(std::sync::atomic::Ordering::SeqCst) {
                self.0.read(buffer)
            } else {
                self.0.inner.read(buffer)
            }
        }
    }
    impl Write for Later {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0.write(bytes)
        }
        fn flush(&mut self) -> io::Result<()> {
            self.0.flush()
        }
    }
    let slow = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let inner = TcpStream::connect(("127.0.0.1", port)).unwrap();
    let under = Later(
        Trickle {
            inner,
            ready: false,
        },
        slow.clone(),
    );
    let (result, _) = connect(
        Box::new(under),
        "db.test",
        authority("rsa-root"),
        Start::Direct,
        Shown::Accepted,
    );
    let mut stream = result.unwrap_or_else(|e| panic!("{e:?}"));
    slow.store(true, std::sync::atomic::Ordering::SeqCst);
    stream.write_all(b"LOGIN").unwrap();
    stream.flush().unwrap();
    let mut answer = Vec::new();
    let mut timeouts = 0;
    while answer.len() < 2 {
        let mut buffer = [0u8; 16];
        match stream.read(&mut buffer) {
            Ok(n) => answer.extend_from_slice(&buffer[..n]),
            Err(e) => {
                assert_eq!(e.kind(), io::ErrorKind::TimedOut);
                timeouts += 1;
                assert!(timeouts < 1000);
            }
        }
    }
    assert_eq!(answer, b"ok");
    assert!(timeouts > 1);
    drop(stream);
    assert_eq!(got.join().unwrap().unwrap(), b"LOGIN");
}

// ---------------------------------------------------------------- through a server

fn jump(extra: Value) -> Server {
    let mut server = json!({"id": "s-1", "name": "db1", "protocol": "ssh",
        "address": "db1.internal", "auth": "password", "has_secret": true,
        "host_key": {"state": "accepted"}, "state": "ready", "revision": 3});
    for (key, value) in extra.as_object().unwrap() {
        server[key] = value.clone();
    }
    serde_json::from_value(server).unwrap()
}

/// A folder that holds the socket of a stand-in Core and what the stand-in `ssh` writes down.
struct World {
    dir: tempfile::TempDir,
    ctx: Ctx,
    list: Servers,
    requests: Arc<Mutex<Vec<Value>>>,
}

fn world() -> World {
    static SSH: Once = Once::new();
    SSH.call_once(|| std::env::set_var("SWITCHYARD_SSH", fixtures().join("fake-ssh-forward.sh")));
    let dir = tempfile::Builder::new()
        .prefix("yt")
        .tempdir_in("/tmp")
        .unwrap();
    let socket = dir.path().join("c.sock");
    let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    let requests = Arc::new(Mutex::new(Vec::new()));
    let log = requests.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { break };
            let mut line = String::new();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            if reader.read_line(&mut line).unwrap_or(0) == 0 {
                continue;
            }
            let request: Value = serde_json::from_str(&line).unwrap();
            let result = match request["method"].as_str().unwrap() {
                "servers.list" => json!({"servers": [], "protocols": ["ssh"],
                    "computer": "this computer", "secret_store": "KWallet", "usable": true}),
                _ => json!({"logged_in": false}),
            };
            let out = json!({"jsonrpc": "2.0", "id": request["id"], "result": result});
            log.lock().unwrap().push(request);
            let _ = writeln!(stream, "{out}");
        }
    });
    let list = serde_json::from_value(json!({"servers": [], "protocols": ["ssh"],
        "computer": "this computer", "secret_store": "KWallet", "usable": true}))
    .unwrap();
    World {
        ctx: Ctx {
            socket,
            session: None,
        },
        dir,
        list,
        requests,
    }
}

impl World {
    fn write(&self, name: &str, content: &str) {
        std::fs::write(self.dir.path().join(name), content).unwrap();
    }

    fn read(&self, name: &str) -> String {
        std::fs::read_to_string(self.dir.path().join(name)).unwrap_or_default()
    }

    fn open(
        &self,
        jump: &Server,
        target: (&str, u16),
    ) -> Result<(Box<dyn Stream>, through::Tunnel), Failure> {
        through::open(&self.ctx, "agent-1", &self.list, "orders", jump, target)
    }

    fn outcomes(&self) -> Vec<String> {
        self.requests
            .lock()
            .unwrap()
            .iter()
            .filter(|r| r["method"] == "servers.result")
            .map(|r| r["params"]["outcome"].as_str().unwrap().to_string())
            .collect()
    }
}

#[test]
fn the_forward_command_is_the_one_of_connect_plus_w() {
    let yard = Path::new("/usr/bin/yard");
    let server = jump(json!({"port": 2222, "user": "deploy"}));
    for (address, spec) in [
        ("db.internal", "db.internal:5432"),
        ("fe80::2", "[fe80::2]:5432"),
    ] {
        let plain = ssh_command(&server, ATTEMPT, yard, &[], false).unwrap();
        let mut want = plain.args.clone();
        for arg in &mut want {
            if arg.starts_with("LocalCommand=") {
                arg.push_str(&format!(
                    " </dev/null >/dev/null; echo switchyard-logged-in:{ATTEMPT} >&2"
                ));
            }
        }
        let end = want.len() - 2;
        want.splice(end..end, ["-W".to_string(), spec.to_string()]);
        let got = forward_command(&server, ATTEMPT, yard, (address, 5432)).unwrap();
        assert_eq!(got.args, want);
        assert_eq!(got.env, plain.env);
    }
    for target in [
        ("-oProxyCommand=x", 5432),
        ("db:5432", 5432),
        ("a b", 5432),
        ("", 5432),
        ("db.internal", 0),
    ] {
        assert!(
            forward_command(&server, ATTEMPT, yard, target).is_err(),
            "{target:?}"
        );
    }
}

#[test]
fn a_talking_local_command_puts_nothing_into_the_tunnel() {
    let w = world();
    w.write("yard", "#!/bin/sh\necho talking; head -c 8 >/dev/null\n");
    let yard = w.dir.path().join("yard");
    std::fs::set_permissions(&yard, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    w.write("logs-in", "");
    let ssh = forward_command(&jump(json!({})), ATTEMPT, &yard, ("db.internal", 5432)).unwrap();
    let mut child = Command::new(fixtures().join("fake-ssh-forward.sh"))
        .args(&ssh.args)
        .envs(ssh.env.iter().map(|(k, v)| (k, v)))
        .env("SWITCHYARD_SOCKET", &w.ctx.socket)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"0123456789abcdef")
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert_eq!(out.stdout, b"0123456789abcdef");
}

#[test]
fn the_forward_is_the_ssh_of_connect() {
    let w = world();
    let (mut stream, tunnel) = w.open(&jump(json!({})), ("fe80::2", 5432)).unwrap();
    tunnel.patience().set(LIMIT);
    let sent: Vec<u8> = (0..1 << 20).map(|i: u32| (i % 251) as u8).collect();
    let mut back = vec![0u8; sent.len()];
    for (out, into) in sent.chunks(16 << 10).zip(back.chunks_mut(16 << 10)) {
        stream.write_all(out).unwrap();
        stream.read_exact(into).unwrap();
    }
    assert_eq!(back, sent);

    let args: Vec<String> = w
        .read("args")
        .split_terminator('\0')
        .map(String::from)
        .collect();
    let attempt = args
        .iter()
        .find_map(|a| a.strip_prefix("LocalCommand="))
        .and_then(|c| c.split(' ').rfind(|word| word.len() == 32))
        .unwrap()
        .to_string();
    let yard = std::env::args().next().unwrap();
    let yard = std::path::absolute(yard).unwrap();
    let want = forward_command(&jump(json!({})), &attempt, &yard, ("fe80::2", 5432)).unwrap();
    assert_eq!(args, want.args);
    assert!(args.contains(&"[fe80::2]:5432".to_string()));

    // The environment of `yard connect`, and no more.
    let ours: Vec<String> = std::env::vars().map(|(k, _)| k).collect();
    let mut added: Vec<String> = w
        .read("env")
        .lines()
        .filter_map(|l| l.split_once('=').map(|(k, _)| k.to_string()))
        .filter(|k| !ours.contains(k) && !["PWD", "SHLVL", "_", "OLDPWD"].contains(&k.as_str()))
        .collect();
    added.retain(|k| k != "SHELL");
    added.sort();
    assert_eq!(
        added,
        [
            "SSH_ASKPASS",
            "SSH_ASKPASS_REQUIRE",
            "SWITCHYARD_ASKPASS",
            "SWITCHYARD_ASKPASS_YARD",
            "SWITCHYARD_SERVERS_REVISION",
            "SWITCHYARD_SESSION_ID",
            "SWITCHYARD_SOCKET",
        ]
        .iter()
        .filter(|k| !ours.contains(&k.to_string()))
        .map(|k| k.to_string())
        .collect::<Vec<_>>()
    );
}

#[test]
fn a_jump_server_that_needs_the_owner_is_not_started() {
    let w = world();
    let needs = jump(json!({"state": "needs_you",
        "problem": {"kind": "refused", "text": "The server refused the login."}}));
    let failure = w
        .open(&needs, ("db.internal", 5432))
        .map(|_| ())
        .unwrap_err();
    assert_eq!(
        failure.message,
        "orders goes through db1: db1 needs the user: the server refused the login. Wait for the user."
    );
    assert_eq!(w.read("args"), "");
    assert!(w.outcomes().is_empty());
}

/// Reads until the tunnel ends.
fn broken(stream: &mut Box<dyn Stream>) {
    let mut buffer = [0u8; 64];
    assert_eq!(stream.read(&mut buffer).unwrap(), 0);
}

#[test]
fn a_refused_forward_is_said() {
    let w = world();
    w.write("behave", "echo 'stdio forwarding failed' >&2; exit 255\n");
    let (mut stream, mut tunnel) = w.open(&jump(json!({})), ("db.internal", 5432)).unwrap();
    broken(&mut stream);
    assert_eq!(
        tunnel.failure().unwrap().message,
        "db1 did not forward to db.internal:5432. It does not allow forwarding, or cannot reach it."
    );
    drop(tunnel);
    // Logged in, not failed; and said once.
    assert_eq!(w.outcomes(), ["ok"]);
}

#[test]
fn the_failure_of_the_server_on_the_way_is_its_own_sentence() {
    let w = world();
    w.write(
        "behave",
        "echo 'Host key verification failed.' >&2; exit 255\n",
    );
    let (mut stream, mut tunnel) = w.open(&jump(json!({})), ("db.internal", 5432)).unwrap();
    broken(&mut stream);
    assert_eq!(
        tunnel.failure().unwrap().message,
        "orders goes through db1: db1: the server's key is not the accepted one."
    );
    drop(tunnel);
    assert_eq!(w.outcomes(), ["host_key"]);
}

#[test]
fn dropping_the_tunnel_ends_ssh() {
    let w = world();
    w.write("behave", "exec sleep 60\n");
    let (stream, tunnel) = w.open(&jump(json!({})), ("db.internal", 5432)).unwrap();
    let end = Instant::now() + LIMIT;
    while w.read("pid").is_empty() {
        assert!(Instant::now() < end);
        std::thread::sleep(Duration::from_millis(20));
    }
    let pid = w.read("pid").trim().to_string();
    let began = Instant::now();
    drop(tunnel);
    assert!(began.elapsed() < Duration::from_secs(8));
    // SAFETY: signal 0 only asks whether the process is there.
    assert_eq!(unsafe { libc::kill(pid.parse().unwrap(), 0) }, -1);
    drop(stream);
    assert_eq!(w.outcomes(), ["failed"]);
}

#[test]
fn an_ssh_that_has_not_logged_in_is_not_the_databases_failure() {
    let w = world();
    w.write("behave", "exec sleep 60\n");
    let (_stream, mut tunnel) = w.open(&jump(json!({})), ("db.internal", 5432)).unwrap();
    assert_eq!(
        tunnel.failure().unwrap().message,
        "orders goes through db1: db1 has not logged in yet."
    );
    // Nothing has ended, so nothing is reported yet.
    assert!(w.outcomes().is_empty());
}

#[test]
fn after_the_login_a_silent_tunnel_is_the_databases_failure() {
    let w = world();
    // What the LocalCommand says on stderr when the login worked.
    w.write("behave", "eval \"${local##*; }\"; exec sleep 60\n");
    let (_stream, mut tunnel) = w.open(&jump(json!({})), ("db.internal", 5432)).unwrap();
    assert!(tunnel.failure().is_none());
}
