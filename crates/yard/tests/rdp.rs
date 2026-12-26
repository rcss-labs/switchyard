//! `yard` and RDP, against stand-ins: a listener that replays what real servers showed, a Core on
//! a temporary socket, and a script in FreeRDP's place.

use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use switchyard_proto::Server;
use yard::commands::Ctx;
use yard::rdp::{self, RdpError, Setup};
use yard::rdp_open::{self, Kind, System};

// Recorded from FreeRDP's shadow server (NLA) and from xrdp (TLS only) in containers; their
// certificates were made there and thrown away. The second half is TLS 1.2 up to
// ServerHelloDone, the certificate in the clear.
const NLA_X224: &[u8] = include_bytes!("fixtures/rdp-nla.x224");
const NLA_TLS: &[u8] = include_bytes!("fixtures/rdp-nla.tls");
const PLAIN_X224: &[u8] = include_bytes!("fixtures/rdp-tls.x224");
const PLAIN_TLS: &[u8] = include_bytes!("fixtures/rdp-tls.tls");
/// What `openssl x509 -fingerprint -sha256` says of the two certificates.
const NLA_PIN: &str = "63:c7:58:50:2d:db:73:7a:38:66:27:63:e5:9b:fa:c0:8f:ca:d3:cf:11:9d:9c:c7:60:a3:45:fc:24:c0:c5:e1";

const PASSWORD: &str = "Pa55 word;$(x)'\"";

#[derive(Clone)]
struct Answers {
    x224: Vec<u8>,
    tls: Vec<u8>,
    /// Say nothing after the request, and keep the connection.
    silent: bool,
}

fn nla() -> Answers {
    Answers {
        x224: NLA_X224.to_vec(),
        tls: NLA_TLS.to_vec(),
        silent: false,
    }
}

/// The port, and what the client sent.
fn rdp_server(answers: Answers) -> (u16, Arc<Mutex<Vec<u8>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let kept = seen.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let (answers, kept) = (answers.clone(), kept.clone());
            std::thread::spawn(move || serve(stream.unwrap(), answers, kept));
        }
    });
    (port, seen)
}

fn serve(mut stream: TcpStream, answers: Answers, seen: Arc<Mutex<Vec<u8>>>) {
    let mut buf = [0u8; 4096];
    let Ok(n) = stream.read(&mut buf) else { return };
    seen.lock().unwrap().extend_from_slice(&buf[..n]);
    if answers.silent {
        std::thread::sleep(Duration::from_secs(20));
        return;
    }
    if stream.write_all(&answers.x224).is_err() || answers.tls.is_empty() {
        return;
    }
    let Ok(n) = stream.read(&mut buf) else { return };
    seen.lock().unwrap().extend_from_slice(&buf[..n]);
    let _ = stream.write_all(&answers.tls);
    // a cut answer ends here, not at the client's time limit
    let _ = stream.shutdown(std::net::Shutdown::Write);
    // until the client closes
    while matches!(stream.read(&mut buf), Ok(n) if n > 0) {}
}

fn read(answers: Answers) -> Result<Vec<u8>, RdpError> {
    let (port, _) = rdp_server(answers);
    rdp::certificate("127.0.0.1", port, Duration::from_secs(3))
}

fn hex_pairs(bytes: &[u8]) -> String {
    let pairs: Vec<String> = bytes.iter().map(|b| format!("{b:02x}")).collect();
    pairs.join(":")
}

#[test]
fn the_certificate_of_a_server_is_read_without_a_login() {
    let (port, seen) = rdp_server(nla());
    let cert = rdp::certificate("127.0.0.1", port, Duration::from_secs(3)).unwrap();
    assert_eq!(hex_pairs(&Sha256::digest(&cert)), NLA_PIN);
    let sent = seen.lock().unwrap().clone();
    // TPKT and an X.224 connection request that asks for TLS and for NLA
    assert_eq!(
        &sent[..19],
        [3, 0, 0, 19, 14, 0xe0, 0, 0, 0, 0, 0, 1, 0, 8, 0, 3, 0, 0, 0]
    );
    // then a ClientHello, and nothing else: no login, no user name
    let record = &sent[19..];
    assert_eq!((record[0], record[5]), (22, 1));
    let length = usize::from(u16::from_be_bytes([record[3], record[4]]));
    assert_eq!(record.len(), 5 + length);

    let second = read(Answers {
        x224: PLAIN_X224.to_vec(),
        tls: PLAIN_TLS.to_vec(),
        silent: false,
    })
    .unwrap();
    assert_eq!(second[0], 0x30);
    assert_ne!(second, cert);
}

#[test]
fn a_certificate_cut_into_many_records_is_read() {
    // the recorded handshake messages, one byte... in records of 7 bytes
    let mut messages = Vec::new();
    let mut rest = NLA_TLS;
    while !rest.is_empty() {
        let length = usize::from(u16::from_be_bytes([rest[3], rest[4]]));
        messages.extend_from_slice(&rest[5..5 + length]);
        rest = &rest[5 + length..];
    }
    let tls = messages
        .chunks(7)
        .flat_map(|chunk| [&[22, 3, 3, 0, chunk.len() as u8][..], chunk].concat())
        .collect();
    let cert = read(Answers { tls, ..nla() }).unwrap();
    assert_eq!(hex_pairs(&Sha256::digest(&cert)), NLA_PIN);
}

#[test]
fn a_port_that_is_not_rdp_is_said() {
    for answer in [
        b"SSH-2.0-OpenSSH_9.6\r\n".to_vec(),
        b"HTTP/1.1 400 Bad Request\r\n\r\n".to_vec(),
        vec![3, 0, 0, 3],
        vec![3, 0, 0xff, 0xff, 14, 0xd0],
        vec![3, 0, 0, 11, 6, 0xf0, 0, 0, 0, 0, 0],
        vec![3, 0],
        vec![],
    ] {
        let got = read(Answers {
            x224: answer.clone(),
            tls: Vec::new(),
            silent: false,
        });
        assert_eq!(got, Err(RdpError::NotRdp), "{answer:?}");
    }
}

#[test]
fn a_server_without_tls_is_said() {
    let without_negotiation = vec![3, 0, 0, 11, 6, 0xd0, 0, 0, 0, 0, 0];
    let failure = vec![3, 0, 0, 19, 14, 0xd0, 0, 0, 0, 0, 0, 3, 0, 8, 0, 2, 0, 0, 0];
    let standard = [&NLA_X224[..15], &[0, 0, 0, 0]].concat();
    for x224 in [without_negotiation, failure, standard] {
        let got = read(Answers {
            x224: x224.clone(),
            tls: Vec::new(),
            silent: false,
        });
        assert!(matches!(got, Err(RdpError::Failed(_))), "{x224:?} {got:?}");
    }
}

#[test]
fn a_server_that_speaks_only_tls_13_is_said() {
    let alert = vec![21, 3, 3, 0, 2, 2, 70];
    let got = read(Answers {
        tls: alert,
        ..nla()
    });
    let Err(RdpError::Failed(sentence)) = got else {
        panic!("{got:?}")
    };
    assert!(sentence.contains("TLS 1.3"), "{sentence}");
}

#[test]
fn cut_answers_are_errors_and_never_a_certificate() {
    for cut in 0..NLA_X224.len() {
        let got = read(Answers {
            x224: NLA_X224[..cut].to_vec(),
            tls: Vec::new(),
            silent: false,
        });
        assert!(got.is_err(), "x224 cut at {cut}");
    }
    let whole = read(nla()).unwrap();
    let ends = NLA_TLS
        .windows(whole.len())
        .position(|w| w == whole)
        .unwrap()
        + whole.len();
    for cut in (0..ends).step_by(7).chain([ends - 1]) {
        let got = read(Answers {
            tls: NLA_TLS[..cut].to_vec(),
            x224: NLA_X224.to_vec(),
            silent: false,
        });
        assert!(got.is_err(), "tls cut at {cut}: {got:?}");
    }
}

#[test]
fn too_long_and_nonsensical_answers_are_errors() {
    let hello = &NLA_TLS[..70];
    let record = |kind: u8, body: &[u8]| {
        let length = (body.len() as u16).to_be_bytes();
        [&[kind, 3, 3, length[0], length[1]][..], body].concat()
    };
    let message = |kind: u8, body: &[u8]| {
        let length = (body.len() as u32).to_be_bytes();
        record(
            22,
            &[&[kind, length[1], length[2], length[3]][..], body].concat(),
        )
    };
    let cases: Vec<(&str, Vec<u8>)> = vec![
        (
            "a record longer than TLS has",
            vec![22, 3, 3, 0xff, 0xff, 0],
        ),
        ("an empty record", [hello, &[22, 3, 3, 0, 0]].concat()),
        (
            "another kind of record",
            [hello, &record(23, b"data")].concat(),
        ),
        ("no handshake at all", b"<html></html>".to_vec()),
        (
            "a message of 16 MB",
            [hello, &record(22, &[11, 0xff, 0xff, 0xff, 0])].concat(),
        ),
        (
            "a certificate before the hello",
            message(11, &[0, 0, 4, 0, 0, 1, 0x30]),
        ),
        (
            "done without a certificate",
            [hello, &message(14, &[])].concat(),
        ),
        ("an empty list", [hello, &message(11, &[0, 0, 0])].concat()),
        (
            "an empty certificate",
            [hello, &message(11, &[0, 0, 3, 0, 0, 0])].concat(),
        ),
        (
            "a list that says more",
            [hello, &message(11, &[0, 0, 9, 0, 0, 1, 0x30])].concat(),
        ),
        (
            "a certificate that says more",
            [hello, &message(11, &[0, 0, 4, 0, 0, 9, 0x30])].concat(),
        ),
        (
            "a list of two bytes",
            [hello, &message(11, &[0, 0])].concat(),
        ),
        (
            "not DER",
            [hello, &message(11, &[0, 0, 4, 0, 0, 1, 0x41])].concat(),
        ),
    ];
    for (what, tls) in cases {
        let got = read(Answers { tls, ..nla() });
        assert!(matches!(got, Err(RdpError::Failed(_))), "{what}: {got:?}");
    }
    // records without end stop at 64 KB, long before the time does
    let endless = [hello.to_vec(), record(22, &[0u8; 16000]).repeat(8)].concat();
    let started = Instant::now();
    assert!(matches!(
        read(Answers {
            tls: endless,
            ..nla()
        }),
        Err(RdpError::Failed(_))
    ));
    assert!(started.elapsed() < Duration::from_secs(2));
}

#[test]
fn nothing_listening_and_silence_are_unreachable() {
    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let limit = Duration::from_millis(500);
    assert_eq!(
        rdp::certificate("127.0.0.1", port, limit),
        Err(RdpError::Unreachable("refused".into()))
    );
    let (port, _) = rdp_server(Answers {
        silent: true,
        ..nla()
    });
    let started = Instant::now();
    assert_eq!(
        rdp::certificate("127.0.0.1", port, limit),
        Err(RdpError::Unreachable("timeout".into()))
    );
    assert!(started.elapsed() < Duration::from_secs(2));
    assert_eq!(
        rdp::certificate("no-such-host.invalid", 3389, limit),
        Err(RdpError::Unreachable("name".into()))
    );
}

// --- a Core, a FreeRDP and a server ---

type Calls = Arc<Mutex<Vec<(String, Value)>>>;

struct Core {
    calls: Calls,
    socket: PathBuf,
}

impl Core {
    fn of(&self, method: &str) -> Vec<Value> {
        let calls = self.calls.lock().unwrap();
        let found = calls.iter().filter(|(m, _)| m == method);
        found.map(|(_, p)| p.clone()).collect()
    }

    fn methods(&self) -> Vec<String> {
        let calls = self.calls.lock().unwrap();
        calls.iter().map(|(m, _)| m.clone()).collect()
    }
}

/// What Core has accepted, and what it lists.
#[derive(Clone)]
struct Book {
    accepted: Option<String>,
    server: Server,
    /// Core does not give the password.
    withholds: bool,
}

fn core(dir: &Path, book: Book) -> Core {
    let socket = dir.join("core.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    let calls = Calls::default();
    let kept = calls.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut line = String::new();
            BufReader::new(&stream).read_line(&mut line).unwrap();
            let request: Value = serde_json::from_str(&line).unwrap();
            let method = request["method"].as_str().unwrap().to_string();
            let params = request["params"].clone();
            kept.lock().unwrap().push((method.clone(), params.clone()));
            let result = match method.as_str() {
                "servers.host_key" => {
                    let asked = params["asked"].as_str().unwrap();
                    let lines: Vec<String> = book
                        .accepted
                        .iter()
                        .map(|key| format!("{asked} x509 {key}"))
                        .collect();
                    json!({ "lines": lines })
                }
                "servers.secret" => json!({ "secret": PASSWORD }),
                "servers.list" => json!({"servers": [book.server], "protocols": ["ssh", "rdp"],
                    "computer": "this computer", "secret_store": "KWallet", "usable": true}),
                _ => json!({}),
            };
            let mut answer = json!({"jsonrpc": "2.0", "id": request["id"], "result": result});
            if book.withholds && method == "servers.secret" {
                answer = json!({"jsonrpc": "2.0", "id": request["id"],
                    "error": {"code": -32004, "message": "not now"}});
            }
            let _ = stream.write_all(format!("{answer}\n").as_bytes());
        }
    });
    Core { calls, socket }
}

fn server(port: u16) -> Server {
    serde_json::from_value(json!({"id": "s1", "name": "win-desk", "protocol": "rdp",
        "address": "127.0.0.1", "port": port, "user": "CORP\\pavel", "auth": "password",
        "has_secret": true, "host_key": {"state": "accepted"}, "state": "ready", "revision": 3}))
    .unwrap()
}

fn accepted_key(answers: &Answers) -> String {
    let cert = read(answers.clone()).unwrap();
    STANDARD.encode(cert)
}

/// A link to the stand-in under `name` in `dir`.
fn program(dir: &Path, name: &str) -> PathBuf {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/fake-freerdp.sh");
    let link = dir.join(name);
    std::os::unix::fs::symlink(script, &link).unwrap();
    link
}

fn beside(program: &Path, what: &str) -> Option<String> {
    std::fs::read_to_string(format!("{}.{what}", program.display())).ok()
}

fn answer_with(program: &Path, what: &str, text: &str) {
    std::fs::write(format!("{}.{what}", program.display()), text).unwrap();
}

struct World {
    dir: tempfile::TempDir,
    core: Core,
    server: Server,
    setup: Setup,
}

fn world_of(answers: Answers, change: impl FnOnce(&mut Book)) -> World {
    let dir = tempfile::tempdir().unwrap();
    let key = accepted_key(&answers);
    let (port, _) = rdp_server(answers);
    let mut book = Book {
        accepted: Some(key),
        server: server(port),
        withholds: false,
    };
    change(&mut book);
    let bin = dir.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    let setup = Setup {
        folders: vec![bin],
        system: System::Kde,
        opener: dir.path().join("bin/open"),
        temp: dir.path().to_path_buf(),
        keep_file: Duration::from_millis(100),
        display: true,
        login_limit: Duration::from_secs(10),
        settle: Duration::from_secs(30),
        connect_limit: Duration::from_secs(3),
    };
    World {
        core: core(dir.path(), book.clone()),
        server: book.server,
        setup,
        dir,
    }
}

fn world() -> World {
    world_of(nla(), |_| {})
}

impl World {
    fn program(&self, name: &str) -> PathBuf {
        program(&self.setup.folders[0], name)
    }

    fn ctx(&self) -> Ctx {
        Ctx {
            socket: self.core.socket.clone(),
            session: Some("sess-1".into()),
        }
    }

    /// `(exit code, stdout, stderr)`
    fn check(&self) -> (i32, String, String) {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = rdp::check_with(&self.ctx(), &self.server, &self.setup, &mut out, &mut err);
        let text = |bytes| String::from_utf8(bytes).unwrap();
        (code, text(out), text(err))
    }

    fn open(&self) -> (i32, String) {
        let mut err = Vec::new();
        let code = rdp_open::open_with(&self.ctx(), "sess-1", "s1", &self.setup, &mut err);
        (code, String::from_utf8(err).unwrap())
    }

    fn outcomes(&self) -> Vec<(String, Option<String>)> {
        let word = |v: &Value| v.as_str().map(str::to_string);
        let results = self.core.of("servers.result");
        results
            .iter()
            .map(|p| {
                assert_eq!(
                    (p["id"].as_str(), p["revision"].as_u64()),
                    (Some("s1"), Some(3))
                );
                assert_eq!(p["session_id"], "sess-1");
                let attempt = p["attempt"].as_str().unwrap();
                assert_eq!(attempt.len(), 32, "{attempt}");
                // the one the certificate was shown with, where it came that far
                let shown = self.core.of("servers.host_key");
                assert!(shown.is_empty() || shown.iter().any(|s| s["attempt"] == p["attempt"]));
                (word(&p["outcome"]).unwrap(), word(&p["detail"]))
            })
            .collect()
    }

    fn outcome(&self) -> String {
        let outcomes = self.outcomes();
        assert_eq!(outcomes.len(), 1, "{outcomes:?}");
        outcomes[0].0.clone()
    }
}

#[test]
fn a_login_that_works_is_said_and_reported() {
    let w = world();
    let freerdp = w.program("xfreerdp3");
    let (code, out, err) = w.check();
    assert_eq!((code, err.as_str()), (0, ""));
    assert_eq!(
        out,
        "win-desk answers over RDP and the login works. It shows a desktop and takes no \
         commands; ask the user to open it.\n"
    );
    assert_eq!(w.outcome(), "ok");
    assert!(beside(&freerdp, "args")
        .unwrap()
        .contains("+auth-only\n/sec:nla\n"));
    assert_eq!(
        w.core.methods(),
        ["servers.host_key", "servers.secret", "servers.result"]
    );
}

#[test]
fn the_password_goes_to_stdin_only() {
    let w = world();
    let freerdp = w.program("xfreerdp3");
    let (_, out, err) = w.check();
    assert_eq!(beside(&freerdp, "stdin").unwrap(), format!("{PASSWORD}\n"));
    for text in [
        beside(&freerdp, "args").unwrap(),
        beside(&freerdp, "env").unwrap(),
        out,
        err,
    ] {
        assert!(!text.contains(PASSWORD), "{text}");
    }
    assert!(beside(&freerdp, "args")
        .unwrap()
        .contains("/from-stdin:force\n"));
}

#[test]
fn one_attempt_goes_with_the_certificate_and_the_secret() {
    let w = world();
    w.program("xfreerdp3");
    w.check();
    let shown = w.core.of("servers.host_key").remove(0);
    let asked = w.core.of("servers.secret").remove(0);
    let attempt = shown["attempt"].as_str().unwrap().to_string();
    assert_eq!(attempt.len(), 32);
    assert!(attempt.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f')));
    assert_eq!(asked["attempt"].as_str(), Some(attempt.as_str()));
    assert_eq!(asked["prompt"], "rdp");
    assert_eq!(shown["key_type"], "x509");
    assert_eq!(shown["asked"], "127.0.0.1");
    // both say which server they mean: the one that was read
    assert_eq!(
        (&shown["revision"], &asked["revision"]),
        (&json!(3), &json!(3))
    );
    // another check is another attempt
    w.check();
    let next = w.core.of("servers.host_key").remove(1);
    assert_ne!(next["attempt"].as_str(), Some(attempt.as_str()));
}

#[test]
fn only_the_accepted_certificate_is_given_to_freerdp() {
    let w = world();
    let freerdp = w.program("xfreerdp3");
    w.check();
    let args = beside(&freerdp, "args").unwrap();
    // a name no certificate has, so that neither a CA nor FreeRDP's own list of known
    // servers lets another one through; and everything else is refused
    let pin = format!("/cert:name:switchyard.invalid,deny,fingerprint:sha256:{NLA_PIN}\n");
    assert!(args.contains(&pin), "{args}");
    assert_eq!(args.matches("/cert").count(), 1);
    assert!(!args.contains("ignore") && !args.contains("tofu"), "{args}");
}

#[test]
fn a_new_or_changed_certificate_stops_before_the_program() {
    for (accepted, says) in [
        (None, "its key has to be accepted in Switchyard"),
        (Some(STANDARD.encode(b"0 another")), "its key has changed"),
    ] {
        let w = world_of(nla(), |book| book.accepted = accepted);
        let freerdp = w.program("xfreerdp3");
        let (code, out, err) = w.check();
        assert_eq!((code, out.as_str()), (255, ""));
        assert!(
            err.starts_with("yard connect: win-desk needs the user: "),
            "{err}"
        );
        assert!(err.contains(says), "{err}");
        assert_eq!(w.outcome(), "host_key");
        assert_eq!(w.core.of("servers.secret"), Vec::<Value>::new());

        let (code, err) = w.open();
        assert_eq!(code, 1);
        assert!(err.contains("certificate"), "{err}");
        assert_eq!(w.core.of("servers.secret"), Vec::<Value>::new());
        assert!(beside(&freerdp, "args").is_none(), "FreeRDP was started");
    }
}

#[test]
fn a_refused_login_is_reported_and_nothing_else_is() {
    // FreeRDP's exit codes; 147 (the connection broke) is how FreeRDP 2 ends on a wrong
    // password of its shadow server
    for (program, version, exit, outcome) in [
        ("xfreerdp3", "3.15.0", 132, "refused"),
        ("xfreerdp3", "3.15.0", 134, "refused"),
        ("xfreerdp3", "3.15.0", 135, "refused"),
        ("xfreerdp3", "3.15.0", 154, "refused"),
        ("xfreerdp", "2.11.7", 147, "refused"),
        ("xfreerdp", "2.11.7", 131, "refused"),
        ("xfreerdp3", "3.15.0", 147, "failed"),
        ("xfreerdp", "3.5.1", 147, "failed"),
        ("xfreerdp3", "3.15.0", 140, "unreachable"),
        ("xfreerdp3", "3.15.0", 143, "failed"),
        ("xfreerdp3", "3.15.0", 0, "ok"),
    ] {
        let w = world();
        let freerdp = w.program(program);
        answer_with(&freerdp, "exit", &exit.to_string());
        answer_with(
            &freerdp,
            "version",
            &format!("This is FreeRDP version {version}\n"),
        );
        let (code, _, err) = w.check();
        assert_eq!(w.outcome(), outcome, "{program} {version} {exit}");
        assert_eq!(code, if outcome == "ok" { 0 } else { 255 }, "{exit} {err}");
        if outcome == "refused" {
            assert_eq!(
                err,
                "yard connect: win-desk needs the user: the server refused the login. Wait for \
                 the user.\n"
            );
        }
    }
}

#[test]
fn a_password_that_core_withholds_starts_no_program() {
    let w = world_of(nla(), |book| book.withholds = true);
    let freerdp = w.program("xfreerdp3");
    let (code, out, err) = w.check();
    assert_eq!((code, out.as_str()), (255, ""));
    assert_eq!(
        err,
        "yard connect: Switchyard could not read the login. Tell the user.\n"
    );
    // as `ssh` ends without a password: Core keeps its own reason and holds nothing back
    assert_eq!(w.outcome(), "refused");
    let (code, err) = w.open();
    assert_eq!(code, 1);
    assert!(err.contains("password could not be read"), "{err}");
    assert!(beside(&freerdp, "args").is_none());
}

#[test]
fn a_login_that_does_not_end_is_given_up() {
    let mut w = world();
    let slow = w.setup.folders[0].join("xfreerdp3");
    std::fs::write(&slow, "#!/bin/sh\nexec sleep 30\n").unwrap();
    std::fs::set_permissions(&slow, std::fs::Permissions::from_mode(0o755)).unwrap();
    w.setup.login_limit = Duration::from_millis(300);
    let started = Instant::now();
    let (code, _, _) = w.check();
    assert_eq!((code, w.outcome().as_str()), (255, "failed"));
    assert!(started.elapsed() < Duration::from_secs(5));
}

#[test]
fn without_freerdp_the_login_is_not_tried_and_the_code_is_0() {
    let w = world();
    w.program("krdc");
    let (code, out, _) = w.check();
    assert_eq!(code, 0);
    assert_eq!(
        out,
        "win-desk answers over RDP. The login was not tried: there is no FreeRDP on this \
         computer.\n"
    );
    assert_eq!(w.outcome(), "reached");
    assert_eq!(w.core.of("servers.secret"), Vec::<Value>::new());
}

#[test]
fn a_login_that_cannot_be_tried_is_said() {
    type Change = fn(&mut Book);
    let cases: [(Change, &str); 3] = [
        (
            |b| b.server.auth = "own".into(),
            "the RDP program asks for the password",
        ),
        (|b| b.server.user = None, "no user name is set"),
        (|b| b.server.has_secret = false, "no password is saved"),
    ];
    for (change, says) in cases {
        let w = world_of(nla(), change);
        let freerdp = w.program("xfreerdp3");
        let (code, out, err) = w.check();
        assert_eq!(code, 0, "{err}");
        assert!(
            out.contains("The login was not tried: ") && out.contains(says),
            "{out}"
        );
        assert!(beside(&freerdp, "args").is_none());
        assert_eq!(w.core.of("servers.secret"), Vec::<Value>::new());
    }
    // no NLA: there is no login before the desktop
    let plain = Answers {
        x224: PLAIN_X224.to_vec(),
        tls: PLAIN_TLS.to_vec(),
        silent: false,
    };
    let w = world_of(plain, |_| {});
    let freerdp = w.program("xfreerdp3");
    let (code, out, _) = w.check();
    assert_eq!(code, 0);
    assert!(out.contains("no login before the desktop"), "{out}");
    assert!(beside(&freerdp, "args").is_none());
    // FreeRDP 2 cannot even try without a display, and says nothing then
    let mut w = world();
    let freerdp = w.program("xfreerdp");
    answer_with(&freerdp, "version", "");
    w.setup.display = false;
    let (code, out, _) = w.check();
    assert_eq!(code, 0);
    assert!(out.contains("needs a display"), "{out}");
    assert_eq!(w.core.of("servers.secret"), Vec::<Value>::new());
    // FreeRDP 3 does it without one
    let mut w = world();
    w.program("xfreerdp");
    w.setup.display = false;
    let (code, out, _) = w.check();
    assert_eq!(code, 0);
    assert!(out.contains("the login works"), "{out}");
}

#[test]
fn a_server_that_does_not_answer_is_reported() {
    let mut w = world();
    w.server.port = Some(
        TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port(),
    );
    let port = w.server.port.unwrap();
    let (code, _, err) = w.check();
    assert_eq!(code, 255);
    assert_eq!(
        err,
        format!(
            "yard connect: win-desk: Could not reach 127.0.0.1: nothing answers on port {port}.\n"
        )
    );
    assert_eq!(
        w.outcomes(),
        [("unreachable".to_string(), Some("refused".to_string()))]
    );
}

#[test]
fn nothing_of_a_server_becomes_an_option() {
    type Change = fn(&mut Server);
    let cases: [Change; 4] = [
        |s| s.address = "-oProxyCommand=x".into(),
        |s| s.address = "a b".into(),
        |s| s.user = Some("-x".into()),
        |s| s.user = Some("a\nb".into()),
    ];
    for change in cases {
        let mut w = world();
        let freerdp = w.program("xfreerdp3");
        change(&mut w.server);
        let (code, _, err) = w.check();
        assert_eq!(code, 255, "{err}");
        assert!(w.core.methods().is_empty());
        assert!(beside(&freerdp, "args").is_none());
    }
}

#[test]
fn a_command_after_the_dashes_is_refused_for_rdp() {
    assert_eq!(
        rdp::takes_no_command(&server(3389)),
        "win-desk is an RDP server: it shows a desktop and takes no commands. Ask the user to \
         open it, or to add the machine as an SSH server."
    );
}

#[test]
fn open_gives_freerdp_the_desktop_and_the_password_on_stdin() {
    for (answers, security) in [
        (nla(), "/sec:nla"),
        (
            Answers {
                x224: PLAIN_X224.to_vec(),
                tls: PLAIN_TLS.to_vec(),
                silent: false,
            },
            "/sec:tls",
        ),
    ] {
        let w = world_of(answers, |_| {});
        let freerdp = w.program("xfreerdp3");
        w.program("krdc");
        let (code, err) = w.open();
        assert_eq!((code, err.as_str()), (0, ""));
        let args = beside(&freerdp, "args").unwrap();
        let port = w.server.port.unwrap();
        assert!(
            args.starts_with(&format!("/v:127.0.0.1:{port}\n/u:CORP\\pavel\n")),
            "{args}"
        );
        assert!(args.contains(&format!("\n{security}\n")), "{args}");
        assert!(
            !args.contains("auth-only") && !args.contains(PASSWORD),
            "{args}"
        );
        assert_eq!(beside(&freerdp, "stdin").unwrap(), format!("{PASSWORD}\n"));
        assert_eq!(
            w.core.methods(),
            [
                "servers.list",
                "servers.host_key",
                "servers.secret",
                "servers.result"
            ]
        );
    }
}

#[test]
fn every_open_that_got_the_password_says_how_the_login_went() {
    for (exit, code, outcome) in [
        // closed by the user or ended by the server
        (0, 0, "ok"),
        (2, 0, "ok"),
        (11, 0, "ok"),
        (132, 1, "refused"),
        (154, 1, "refused"),
        (131, 1, "failed"),
        (143, 1, "failed"),
        (145, 1, "failed"),
    ] {
        let w = world();
        let freerdp = w.program("xfreerdp3");
        answer_with(&freerdp, "exit", &exit.to_string());
        let (got, err) = w.open();
        assert_eq!(got, code, "{exit} {err}");
        assert_eq!(err.lines().count(), code as usize, "{err}");
        assert_eq!(w.outcome(), outcome, "{exit}");
    }
}

#[test]
fn open_says_ok_while_the_desktop_is_still_open() {
    // what a FreeRDP writes once the desktop is there
    let marker = "[INFO][com.freerdp.gdi] - [gdi_init_ex]: Local framebuffer format  X\n";
    for (says, settle) in [
        (Some(marker), Duration::from_secs(30)),
        // or it has not ended for a while: a refusal ends it at once
        (None, Duration::from_millis(200)),
    ] {
        let mut w = world();
        w.setup.settle = settle;
        let freerdp = w.program("xfreerdp3");
        if let Some(says) = says {
            answer_with(&freerdp, "out", says);
        }
        answer_with(&freerdp, "sleep", "3");
        // closing the window of a session that was there is no failure
        answer_with(&freerdp, "exit", "145");
        std::thread::scope(|scope| {
            let open = scope.spawn(|| w.open());
            let started = Instant::now();
            while w.outcomes().is_empty() && started.elapsed() < Duration::from_secs(2) {
                std::thread::sleep(Duration::from_millis(20));
            }
            assert_eq!(w.outcomes(), [("ok".to_string(), None)], "{says:?}");
            assert!(!open.is_finished());
            assert_eq!(open.join().unwrap(), (0, String::new()));
        });
        // and the end is told too
        assert_eq!(w.outcomes().len(), 2);
        assert_eq!(w.outcomes()[1].0, "ok");
    }
}

#[test]
fn a_freerdp_that_cannot_be_started_is_reported() {
    let w = world();
    let broken = w.setup.folders[0].join("xfreerdp3");
    std::fs::write(&broken, "#!/no/such/shell\n").unwrap();
    std::fs::set_permissions(&broken, std::fs::Permissions::from_mode(0o755)).unwrap();
    let (code, err) = w.open();
    assert_eq!((code, w.outcome().as_str()), (1, "failed"), "{err}");
    assert!(err.contains("could not be started"), "{err}");
}

#[test]
fn the_rdp_file_holds_no_password_and_goes_away() {
    let mut w = world();
    w.setup.system = System::MacOs;
    let apps = w.setup.folders[0].join("Windows App.app");
    std::fs::create_dir(&apps).unwrap();
    let opener = w.program("open");
    let (code, err) = w.open();
    assert_eq!((code, err.as_str()), (0, ""));
    let args: Vec<String> = beside(&opener, "args")
        .unwrap()
        .lines()
        .map(str::to_string)
        .collect();
    assert_eq!(args[..2], ["-a".to_string(), apps.display().to_string()]);
    let file = PathBuf::from(&args[2]);
    assert!(file.starts_with(w.dir.path()) && file.extension().unwrap() == "rdp");
    let text = beside(&opener, "file").unwrap();
    let port = w.server.port.unwrap();
    assert_eq!(
        text,
        format!("full address:s:127.0.0.1:{port}\r\nusername:s:CORP\\pavel\r\n")
    );
    // it was only the owner's to read, and is gone with its folder
    let copy = PathBuf::from(format!("{}.file", opener.display()));
    assert_eq!(copy.metadata().unwrap().permissions().mode() & 0o777, 0o600);
    assert!(!file.exists() && !file.parent().unwrap().exists());
    assert_eq!(w.core.of("servers.secret"), Vec::<Value>::new());
}

#[test]
fn the_desktops_own_gets_address_and_user_and_no_password() {
    for (system, name, args) in [
        (System::Kde, "krdc", "rdp://CORP%5Cpavel@127.0.0.1:PORT\n"),
        (
            System::Gnome,
            "remmina",
            "-c\nrdp://CORP%5Cpavel@127.0.0.1:PORT\n",
        ),
        (
            System::Gnome,
            "gnome-connections",
            "rdp://CORP%5Cpavel@127.0.0.1:PORT\n",
        ),
    ] {
        let mut w = world();
        w.setup.system = system;
        let desktops = w.program(name);
        let (code, err) = w.open();
        assert_eq!(code, 0, "{err}");
        let port = w.server.port.unwrap().to_string();
        assert_eq!(
            beside(&desktops, "args").unwrap(),
            args.replace("PORT", &port)
        );
        assert_eq!(beside(&desktops, "stdin").unwrap(), "");
        assert_eq!(w.core.of("servers.secret"), Vec::<Value>::new());
    }
}

#[test]
fn a_server_whose_program_asks_goes_to_one_that_can_ask() {
    // xfreerdp asks on a terminal, and an app has none
    let w = world_of(nla(), |b| b.server.auth = "own".into());
    let freerdp = w.program("xfreerdp3");
    let krdc = w.program("krdc");
    assert_eq!(w.open().0, 0);
    assert!(beside(&freerdp, "args").is_none() && beside(&krdc, "args").is_some());

    let w = world_of(nla(), |b| b.server.auth = "own".into());
    let freerdp = w.program("xfreerdp3");
    let (code, err) = w.open();
    assert_eq!(code, 1);
    assert!(err.contains("Password"), "{err}");
    assert!(beside(&freerdp, "args").is_none());
}

#[test]
fn freerdp_wins_and_the_desktops_own_is_next() {
    use Kind::*;
    let dir = tempfile::tempdir().unwrap();
    let folder = |name: &str, programs: &[&str]| {
        let folder = dir.path().join(name);
        std::fs::create_dir(&folder).unwrap();
        for p in programs {
            if let Some(app) = p.strip_suffix('/') {
                std::fs::create_dir(folder.join(app)).unwrap();
            } else {
                program(&folder, p);
            }
        }
        folder
    };
    let empty = folder("empty", &[]);
    let desktops = folder(
        "desktops",
        &["krdc", "remmina", "gnome-connections", "Windows App.app/"],
    );
    let old = folder("old", &["xfreerdp", "sdl-freerdp"]);
    let new = folder("new", &["xfreerdp3", "sdl-freerdp3"]);
    let remmina = folder("remmina", &["remmina"]);
    let older = folder("older", &["Microsoft Remote Desktop.app/"]);
    // a file that cannot be run is no program
    let plain = folder("plain", &[]);
    std::fs::write(plain.join("xfreerdp3"), "").unwrap();

    let all = [System::MacOs, System::Kde, System::Gnome];
    for system in all {
        assert_eq!(
            rdp_open::programs(&[empty.clone(), plain.clone()], system),
            None
        );
        assert_eq!(rdp_open::programs(&[PathBuf::from("bin")], system), None);
    }
    let found = |folders: &[&PathBuf], system| {
        let folders: Vec<PathBuf> = folders.iter().map(|f| (*f).clone()).collect();
        let found = rdp_open::programs(&folders, system)?;
        let name = found
            .path
            .file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .to_string();
        Some((found.kind, name))
    };
    let is = |kind, name: &str| Some((kind, name.to_string()));
    // FreeRDP, also when the desktop's own comes first on the path; 3 before 2
    for system in [System::Kde, System::Gnome] {
        assert_eq!(
            found(&[&desktops, &old, &new], system),
            is(FreeRdp3, "xfreerdp3")
        );
        assert_eq!(found(&[&desktops, &old], system), is(FreeRdp2, "xfreerdp"));
    }
    // on a Mac the SDL one first: xfreerdp needs an X server there
    assert_eq!(found(&[&new], System::MacOs), is(FreeRdp3, "sdl-freerdp3"));
    assert_eq!(found(&[&old], System::MacOs), is(FreeRdp2, "sdl-freerdp"));
    assert_eq!(found(&[&desktops], System::Kde), is(Krdc, "krdc"));
    assert_eq!(
        found(&[&desktops], System::Gnome),
        is(Connections, "gnome-connections")
    );
    assert_eq!(found(&[&remmina], System::Gnome), is(Remmina, "remmina"));
    assert_eq!(
        found(&[&desktops], System::MacOs),
        is(WindowsApp, "Windows App.app")
    );
    assert_eq!(
        found(&[&older], System::MacOs),
        is(WindowsApp, "Microsoft Remote Desktop.app")
    );
    assert_eq!(found(&[&older], System::Gnome), None);
}

#[test]
fn a_mac_looks_in_homebrews_folders_after_the_path() {
    let path = std::ffi::OsString::from("/usr/bin:relative:/bin");
    let folders = |system| {
        rdp_open::search_folders(Some(&path), Some(Path::new("/Users/o")), system)
            .iter()
            .map(|p| p.display().to_string())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        folders(System::MacOs),
        [
            "/usr/bin",
            "/bin",
            "/opt/homebrew/bin",
            "/usr/local/bin",
            "/Applications",
            "/Users/o/Applications"
        ]
    );
    assert_eq!(folders(System::Kde), ["/usr/bin", "/bin"]);
}

#[test]
fn no_program_says_how_to_get_one() {
    for (system, command) in [
        (System::Kde, "sudo apt install freerdp3-x11"),
        (System::MacOs, "brew install freerdp"),
    ] {
        let mut w = world();
        w.setup.system = system;
        let (code, err) = w.open();
        assert_eq!(code, 1);
        assert!(
            err.contains("No RDP program was found. Install FreeRDP"),
            "{err}"
        );
        assert!(err.contains(command), "{err}");
    }
}
