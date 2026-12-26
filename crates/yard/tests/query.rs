//! `yard query` and the try of a database, against a stand-in Core on a temporary socket and
//! stand-ins for the way to the database and for the two protocols. No database is started.

use bson::doc;
use chrono::{DateTime, Utc};
use clap::Parser;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use switchyard_proto::{Access, AccessReport, AwsLogin, Server, Servers};
use yard::commands::{Cli, Ctx, Failure};
use yard::query::aws::AwsFailed;
use yard::query::output::Table;
use yard::query::postgres::CancelKey;
use yard::query::tls::{NoTls, Shown, Start, TlsFailed, Trust};
use yard::query::transport::{NotReached, Patience, Stream};
use yard::query::{
    self, AskSecret, Database, Dialed, Ended, Failed, Go, Held, Hold, Limits, Login, QueryArgs,
    RowSink, Secret, Session, Show, Statement, Way,
};

const PASSWORD: &str = "test-pw-Zr8!q";
const TOKEN: &str = "test-token-9Xy";
const LEAF: &[u8] = b"the certificate of the database";

/// What happened, in order: the calls of Core and what reached the database.
type Log = Arc<Mutex<Vec<Value>>>;

fn note(log: &Log, event: Value) {
    log.lock().unwrap().push(event);
}

fn server(extra: Value) -> Value {
    let mut server = json!({"id": "d-1", "name": "orders", "protocol": "postgres",
        "address": "orders.internal", "user": "agent_ro", "database": "shop",
        "auth": "password", "has_secret": true, "tls": {"mode": "public"},
        "host_key": {"state": "accepted"}, "state": "ready", "revision": 3});
    for (key, value) in extra.as_object().unwrap() {
        server[key] = value.clone();
    }
    server.as_object_mut().unwrap().retain(|_, v| !v.is_null());
    server
}

fn jump() -> Value {
    json!({"id": "j-1", "name": "db1", "protocol": "ssh", "address": "db1.internal",
        "auth": "own", "has_secret": false, "host_key": {"state": "accepted"},
        "state": "ready", "revision": 1})
}

#[derive(Default)]
struct Core {
    servers: Vec<Value>,
    /// What `servers.host_key` says of the certificate that is shown.
    certificate: &'static str,
    withholds: bool,
    /// How long `servers.result` takes to be answered.
    slow_result: Duration,
}

struct World {
    _dir: tempfile::TempDir,
    socket: PathBuf,
    log: Log,
    core: Arc<Mutex<Core>>,
    way: Arc<Mutex<WayScript>>,
    database: Arc<Mutex<DatabaseScript>>,
    signal: Arc<AtomicBool>,
}

struct WayScript {
    usable: Result<(), NoTls>,
    token: Result<(), AwsFailed>,
    unreached: Option<NotReached>,
    tls: Option<fn() -> TlsFailed>,
    through: Option<&'static str>,
    broke: Option<&'static str>,
    /// What never answers: `token`, `direct` or `tls`.
    hangs: &'static str,
    /// TLS that gives a stream without having shown a certificate.
    unshown: bool,
    watch: Duration,
    /// The far ends of the streams that were given.
    far: Vec<UnixStream>,
}

impl Default for WayScript {
    fn default() -> Self {
        WayScript {
            usable: Ok(()),
            token: Ok(()),
            unreached: None,
            tls: None,
            through: None,
            broke: None,
            hangs: "",
            unshown: false,
            watch: Duration::from_millis(100),
            far: Vec::new(),
        }
    }
}

#[derive(Clone)]
enum Answer {
    Rows(Vec<Vec<Option<&'static str>>>, bool),
    Fails(Failed),
    Documents(Vec<bson::Document>),
    Never,
}

struct DatabaseScript {
    asks: bool,
    login: Option<Failed>,
    due: Option<bool>,
    check: Result<AccessReport, Failed>,
    check_never: bool,
    begin: Option<Failed>,
    answer: Answer,
}

impl Default for DatabaseScript {
    fn default() -> Self {
        DatabaseScript {
            asks: true,
            login: None,
            due: Some(false),
            check: Ok(AccessReport {
                reads_only: true,
                findings: Vec::new(),
            }),
            check_never: false,
            begin: None,
            answer: Answer::Rows(vec![vec![Some("1"), Some("a@b")]], false),
        }
    }
}

struct FakeWay {
    log: Log,
    script: Arc<Mutex<WayScript>>,
    signal: Arc<AtomicBool>,
}

struct Tunnel {
    log: Log,
    broke: Option<&'static str>,
}

impl Hold for Tunnel {
    fn failure(&mut self) -> Option<Failure> {
        self.broke.map(Failure::new)
    }
}

impl Drop for Tunnel {
    fn drop(&mut self) {
        note(&self.log, json!({"event": "tunnel ended"}));
    }
}

impl FakeWay {
    fn hang(&self, at: &str) {
        let hangs = self.script.lock().unwrap().hangs;
        if hangs == at {
            std::thread::sleep(Duration::from_secs(60));
        }
    }

    fn stream(&self) -> Box<dyn Stream> {
        let (near, far) = UnixStream::pair().unwrap();
        self.script.lock().unwrap().far.push(far);
        Box::new(near)
    }
}

impl Way for FakeWay {
    fn usable(&self) -> Result<(), NoTls> {
        self.script.lock().unwrap().usable
    }
    fn token(
        &self,
        _: &AwsLogin,
        _: &str,
        _: u16,
        _: &str,
        limit: Duration,
    ) -> Result<Secret, AwsFailed> {
        note(&self.log, json!({"event": "token"}));
        assert!(limit <= Duration::from_secs(20));
        self.hang("token");
        let token = self.script.lock().unwrap().token;
        token.map(|()| Secret::new(TOKEN.into()))
    }
    fn stop_token(&self) {
        note(&self.log, json!({"event": "aws ended"}));
    }
    fn direct(&self, address: &str, port: u16, limit: Duration) -> Result<Dialed, NotReached> {
        note(
            &self.log,
            json!({"event": "direct", "to": format!("{address}:{port}")}),
        );
        if let Some(why) = self.script.lock().unwrap().unreached {
            return Err(why);
        }
        self.hang("direct");
        Ok((self.stream(), Patience::new(limit)))
    }
    fn through(
        &self,
        _: &Ctx,
        _: &str,
        _: &Servers,
        database: &str,
        jump: &Server,
        target: (&str, u16),
    ) -> Result<Held, Failure> {
        note(
            &self.log,
            json!({"event": "through", "jump": jump.name, "to": format!("{}:{}", target.0, target.1)}),
        );
        let (through, broke) = {
            let script = self.script.lock().unwrap();
            (script.through, script.broke)
        };
        if let Some(sentence) = through {
            return Err(Failure::new(format!(
                "{database} goes through {}: {sentence}",
                jump.name
            )));
        }
        let tunnel = Tunnel {
            log: self.log.clone(),
            broke,
        };
        let patience = Patience::new(Duration::from_secs(45));
        Ok((self.stream(), patience, Box::new(tunnel)))
    }
    fn tls(
        &self,
        stream: Box<dyn Stream>,
        name: &str,
        trust: Trust,
        start: Start,
        show: Show,
    ) -> Result<Box<dyn Stream>, TlsFailed> {
        note(
            &self.log,
            json!({"event": "tls", "name": name, "trust": format!("{trust:?}"), "start": format!("{start:?}")}),
        );
        self.hang("tls");
        if let Some(failed) = self.script.lock().unwrap().tls {
            return Err(failed());
        }
        if self.script.lock().unwrap().unshown {
            return Ok(stream);
        }
        match show(LEAF).map_err(TlsFailed::NotShown)? {
            Shown::Accepted => Ok(stream),
            other => Err(TlsFailed::NotAccepted(other)),
        }
    }
    fn watch_every(&self) -> Duration {
        self.script.lock().unwrap().watch
    }
    fn signalled(&self) -> bool {
        self.signal.load(Ordering::SeqCst)
    }
}

struct FakeDatabase {
    log: Log,
    script: Arc<Mutex<DatabaseScript>>,
}

struct FakeSession {
    log: Log,
    script: Arc<Mutex<DatabaseScript>>,
}

impl Database for FakeDatabase {
    fn login(
        &self,
        protocol: &str,
        _stream: Box<dyn Stream>,
        login: &Login,
        ask: AskSecret,
        verified_tls: bool,
        limits: &Limits,
    ) -> Result<Box<dyn Session>, Failed> {
        let (asks, refusal) = {
            let script = self.script.lock().unwrap();
            (script.asks, script.login.clone())
        };
        note(
            &self.log,
            json!({"event": "login", "protocol": protocol, "user": login.user,
                "database": login.database, "verified": verified_tls,
                "seconds": limits.seconds, "rows": limits.rows}),
        );
        if asks {
            let secret = ask()?;
            note(
                &self.log,
                json!({"event": "password", "sent": secret.expose()}),
            );
        }
        if let Some(failed) = refusal {
            return Err(failed);
        }
        Ok(Box::new(FakeSession {
            log: self.log.clone(),
            script: self.script.clone(),
        }))
    }
    fn due(&self, access: Option<&Access>, now: DateTime<Utc>) -> bool {
        match self.script.lock().unwrap().due {
            Some(due) => due,
            None => access.is_none_or(|a| now - a.checked_at >= chrono::Duration::days(1)),
        }
    }
}

impl Session for FakeSession {
    fn cancel_key(&self) -> Option<CancelKey> {
        Some(CancelKey {
            process_id: 7,
            secret_key: 9,
        })
    }
    fn check(&mut self) -> Result<AccessReport, Failed> {
        note(&self.log, json!({"event": "check"}));
        let (never, check) = {
            let script = self.script.lock().unwrap();
            (script.check_never, script.check.clone())
        };
        if never {
            std::thread::sleep(Duration::from_secs(60));
        }
        check
    }
    fn begin(&mut self) -> Result<(), Failed> {
        match self.script.lock().unwrap().begin.clone() {
            Some(failed) => Err(failed),
            None => Ok(()),
        }
    }
    fn run(
        &mut self,
        statement: Statement,
        rows: u32,
        sink: &mut dyn RowSink,
    ) -> Result<Ended, Failed> {
        let statement = match statement {
            Statement::Sql(statement) => statement,
            Statement::Mongo(command) => command.document().to_string(),
        };
        note(
            &self.log,
            json!({"event": "statement", "text": statement, "rows": rows}),
        );
        let answer = self.script.lock().unwrap().answer.clone();
        match answer {
            Answer::Rows(values, more) => {
                sink.columns(&["id".into(), "email".into()]);
                for row in values {
                    let row: Vec<Option<&[u8]>> =
                        row.iter().map(|v| v.map(str::as_bytes)).collect();
                    if sink.row(&row) == Go::Stop {
                        return Ok(Ended { more: true });
                    }
                }
                Ok(Ended { more })
            }
            Answer::Fails(failed) => Err(failed),
            Answer::Documents(documents) => {
                for document in documents {
                    sink.document(&document);
                }
                Ok(Ended { more: false })
            }
            Answer::Never => {
                std::thread::sleep(Duration::from_secs(60));
                Err(Failed::Closed)
            }
        }
    }
}

fn world(servers: Vec<Value>) -> World {
    let dir = tempfile::Builder::new()
        .prefix("yq")
        .tempdir_in("/tmp")
        .unwrap();
    let socket = dir.path().join("c.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    let log: Log = Arc::default();
    let core = Arc::new(Mutex::new(Core {
        servers,
        certificate: "accepted",
        withholds: false,
        slow_result: Duration::ZERO,
    }));
    let (seen, held) = (log.clone(), core.clone());
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else { break };
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut writer = stream;
            let mut line = String::new();
            if reader.read_line(&mut line).unwrap_or(0) == 0 {
                continue;
            }
            let request: Value = serde_json::from_str(&line).unwrap();
            let method = request["method"].as_str().unwrap();
            let params = &request["params"];
            if method != "servers.list" {
                note(&seen, json!({"event": method, "params": params}));
            }
            let core = held.lock().unwrap();
            let result = match method {
                "servers.list" => Ok(json!({"servers": core.servers, "protocols": ["ssh", "rdp"],
                    "computer": "this computer", "secret_store": "KWallet", "usable": true})),
                "servers.secret" if core.withholds => Err("The password was held back."),
                "servers.secret" => Ok(json!({"secret": PASSWORD})),
                "servers.host_key" if params.get("key").is_some() => {
                    let key = params["key"].as_str().unwrap();
                    Ok(json!({"lines": match core.certificate {
                        "accepted" => vec![format!("orders.internal x509 {key}")],
                        "changed" => vec!["orders.internal x509 b3RoZXI=".to_string()],
                        _ => Vec::new(),
                    }}))
                }
                "servers.host_key" if params.get("trust").is_some() => Ok(json!({"lines": []})),
                "servers.host_key" => Ok(json!({"lines": ["orders.internal x509-ca Y2E="]})),
                "servers.result" => Ok(json!({"logged_in": false})),
                _ => Err("no such method"),
            };
            let slow = core.slow_result;
            drop(core);
            if method == "servers.result" && !slow.is_zero() {
                std::thread::sleep(slow);
                note(&seen, json!({"event": "result answered"}));
            }
            let out = match result {
                Ok(result) => json!({"jsonrpc": "2.0", "id": request["id"], "result": result}),
                Err(message) => json!({"jsonrpc": "2.0", "id": request["id"],
                    "error": {"code": -32004, "message": message}}),
            };
            let _ = writeln!(writer, "{out}");
        }
    });
    World {
        _dir: dir,
        socket,
        log,
        core,
        way: Arc::default(),
        database: Arc::default(),
        signal: Arc::default(),
    }
}

fn orders(extra: Value) -> World {
    world(vec![server(extra), jump()])
}

struct Ran {
    code: i32,
    out: String,
    err: String,
}

impl World {
    fn ctx(&self) -> Ctx {
        Ctx {
            socket: self.socket.clone(),
            session: None,
        }
    }

    fn parts(&self) -> (Arc<dyn Way>, Arc<dyn Database>) {
        (
            Arc::new(FakeWay {
                log: self.log.clone(),
                script: self.way.clone(),
                signal: self.signal.clone(),
            }),
            Arc::new(FakeDatabase {
                log: self.log.clone(),
                script: self.database.clone(),
            }),
        )
    }

    fn way(&self) -> std::sync::MutexGuard<'_, WayScript> {
        self.way.lock().unwrap()
    }

    fn database(&self) -> std::sync::MutexGuard<'_, DatabaseScript> {
        self.database.lock().unwrap()
    }

    fn core(&self) -> std::sync::MutexGuard<'_, Core> {
        self.core.lock().unwrap()
    }

    fn run(&self, args: QueryArgs, input: &[u8]) -> Ran {
        let (way, database) = self.parts();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let mut input = input;
        let code = query::run_with(
            &self.ctx(),
            args,
            way,
            database,
            &mut input,
            &mut out,
            &mut err,
        );
        Ran {
            code,
            out: String::from_utf8(out).unwrap(),
            err: String::from_utf8(err).unwrap(),
        }
    }

    fn query(&self, extra: &[&str]) -> Ran {
        let mut args = vec!["orders", "SELECT id, email FROM t"];
        args.extend(extra);
        self.run(parsed(&args), b"")
    }

    fn check(&self) -> Ran {
        let (way, database) = self.parts();
        let list: Servers = serde_json::from_value(json!({"servers": self.core().servers,
            "protocols": [], "computer": "this computer", "secret_store": "KWallet",
            "usable": true}))
        .unwrap();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = query::check_with(
            &self.ctx(),
            "agent-1",
            &list,
            &list.servers[0],
            way,
            database,
            &mut out,
            &mut err,
        );
        Ran {
            code,
            out: String::from_utf8(out).unwrap(),
            err: String::from_utf8(err).unwrap(),
        }
    }

    fn events(&self) -> Vec<String> {
        self.log
            .lock()
            .unwrap()
            .iter()
            .map(|e| e["event"].as_str().unwrap().to_string())
            .collect()
    }

    fn all(&self, event: &str) -> Vec<Value> {
        self.log
            .lock()
            .unwrap()
            .iter()
            .filter(|e| e["event"] == event)
            .cloned()
            .collect()
    }

    fn results(&self) -> Vec<Value> {
        self.all("servers.result")
            .into_iter()
            .map(|e| e["params"].clone())
            .collect()
    }

    fn outcomes(&self) -> Vec<(String, String)> {
        self.results()
            .iter()
            .map(|r| {
                (
                    r["outcome"].as_str().unwrap().to_string(),
                    r["detail"].as_str().unwrap_or_default().to_string(),
                )
            })
            .collect()
    }

    fn command(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_yard"))
            .args(args)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("SWITCHYARD_SOCKET", &self.socket)
            .env("SWITCHYARD_SESSION_ID", "agent-1")
            .stdin(Stdio::null())
            .output()
            .unwrap()
    }
}

fn parsed(args: &[&str]) -> QueryArgs {
    let mut line = vec!["yard", "query"];
    line.extend(args);
    line.extend(["--session", "agent-1"]);
    match Cli::try_parse_from(line).unwrap().command {
        yard::commands::Command::Query(args) => args,
        _ => panic!("not a query"),
    }
}

fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
    list.iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect()
}

// ---------------------------------------------------------------- the order of the calls

#[test]
fn the_calls_come_in_the_order_of_the_contract() {
    let ordinary = [
        "direct",
        "tls",
        "servers.host_key",
        "login",
        "servers.secret",
        "password",
        "servers.result",
        "statement",
    ];
    for (mode, trust, expected) in [
        ("public", Some("authority"), ordinary.to_vec()),
        ("pinned", None, ordinary.to_vec()),
        (
            "ca",
            Some("authority"),
            [&["servers.host_key"][..], &ordinary].concat(),
        ),
        (
            "none",
            Some("none"),
            vec![
                "through",
                "servers.host_key",
                "login",
                "servers.secret",
                "password",
                "servers.result",
                "statement",
                "tunnel ended",
            ],
        ),
    ] {
        let mut extra = json!({"tls": {"mode": mode}});
        if mode == "none" {
            extra["through"] = json!("j-1");
        }
        let w = orders(extra);
        let ran = w.query(&[]);
        assert_eq!(ran.code, 0, "{mode}: {}", ran.err);
        assert_eq!(ran.out, "id\temail\n1\ta@b\n");
        assert_eq!(w.events(), expected, "{mode}");

        let calls: Vec<Value> = w
            .log
            .lock()
            .unwrap()
            .iter()
            .filter(|e| e.get("params").is_some())
            .map(|e| e["params"].clone())
            .collect();
        let attempt = calls[0]["attempt"].as_str().unwrap().to_string();
        assert_eq!(attempt.len(), 32);
        for call in &calls {
            assert_eq!(call["attempt"], attempt.as_str());
            assert_eq!(call["revision"], 3);
            assert_eq!(call["id"], "d-1");
            assert_eq!(call["session_id"], "agent-1");
        }
        let shown = w.all("servers.host_key");
        let last = &shown[shown.len() - 1]["params"];
        assert_eq!(last["trust"].as_str(), trust, "{mode}");
        assert_eq!(last.get("key").is_some(), mode != "none", "{mode}");
        assert_eq!(w.all("servers.secret")[0]["params"]["prompt"], "postgres");
        assert_eq!(w.outcomes(), pairs(&[("ok", "")]));
        assert!(w.results()[0].get("access").is_none());
        let login = &w.all("login")[0];
        assert_eq!(login["verified"], mode != "none");
        assert_eq!(login["database"], "shop");
        if mode == "ca" {
            assert_eq!(w.all("tls")[0]["trust"], "Authority([[99, 97]])");
        }
        if mode != "none" {
            assert_eq!(w.all("tls")[0]["start"], "Postgres");
        }
    }
}

#[test]
fn the_secret_is_asked_only_when_the_database_asks() {
    let w = orders(json!({}));
    w.database().asks = false;
    assert_eq!(w.query(&[]).code, 0);
    assert!(w.all("servers.secret").is_empty());

    let w = orders(json!({}));
    let ran = w.query(&[]);
    assert_eq!(w.all("password")[0]["sent"], PASSWORD);
    assert!(!ran.out.contains(PASSWORD) && !ran.err.contains(PASSWORD));
    let around = std::env::vars_os().flat_map(|(name, value)| [name, value]);
    for text in around.chain(std::env::args_os()) {
        assert!(!text.to_string_lossy().contains(PASSWORD));
    }

    let w = orders(json!({}));
    w.core().withholds = true;
    let ran = w.query(&[]);
    assert_eq!(ran.code, 255);
    assert_eq!(ran.err, "yard query: orders: The password was held back.\n");
    assert!(w.all("statement").is_empty() && w.results().is_empty());
}

#[test]
fn an_aws_login_takes_the_token_before_it_connects() {
    let aws = json!({"auth": "aws_sso", "aws": {"profile": "admin", "region": "eu-west-1"}});
    let w = orders(aws.clone());
    assert_eq!(w.query(&[]).code, 0);
    assert_eq!(w.events()[0], "token");
    assert_eq!(w.all("password")[0]["sent"], TOKEN);
    assert!(w.all("servers.secret").is_empty());

    for (failed, outcome, detail, said) in [
        (
            AwsFailed::Expired,
            "aws_login",
            "",
            "aws sso login --profile admin",
        ),
        (
            AwsFailed::NotSso,
            "aws_login",
            "profile",
            "admin is not an SSO profile.",
        ),
        (
            AwsFailed::NoProgram,
            "no_program",
            "",
            "no `aws` program on this computer",
        ),
        (
            AwsFailed::Failed,
            "failed",
            "yard: aws made no token",
            "aws made no token",
        ),
    ] {
        let w = orders(aws.clone());
        w.way().token = Err(failed);
        let ran = w.query(&[]);
        assert_eq!(ran.code, 255);
        assert!(ran.err.contains(said), "{}", ran.err);
        assert_eq!(w.outcomes(), pairs(&[(outcome, detail)]));
        assert!(w.all("direct").is_empty());
    }
}

#[test]
fn a_certificate_core_does_not_accept_ends_before_the_login() {
    for (certificate, said) in [("new", "has to be accepted"), ("changed", "has changed")] {
        let w = orders(json!({"tls": {"mode": "pinned"}}));
        w.core().certificate = certificate;
        let ran = w.query(&[]);
        assert_eq!(ran.code, 255);
        assert!(ran.err.contains(said), "{}", ran.err);
        assert_eq!(w.outcomes(), pairs(&[("host_key", "")]));
        assert!(w.all("login").is_empty() && w.all("servers.secret").is_empty());
    }
}

#[test]
fn what_cannot_be_reached_is_said_and_reported() {
    type Case = (fn(&mut WayScript), &'static str, &'static str, &'static str);
    let cases: [Case; 8] = [
        (
            |w| w.unreached = Some(NotReached::NoRoute),
            "unreachable",
            "",
            "There is no way to orders.internal from here.",
        ),
        (
            |w| w.tls = Some(|| TlsFailed::Timeout),
            "unreachable",
            "timeout",
            "orders.internal did not answer in time.",
        ),
        (
            |w| w.tls = Some(|| TlsFailed::Closed),
            "failed",
            "orders.internal closed the connection during TLS.",
            "closed the connection",
        ),
        (
            |w| w.unreached = Some(NotReached::Refused),
            "unreachable",
            "refused",
            "nothing answers on port 5432",
        ),
        (
            |w| w.unreached = Some(NotReached::Name),
            "unreachable",
            "name",
            "the name was not found",
        ),
        (
            |w| w.usable = Err(NoTls::Cpu),
            "no_tls",
            "cpu",
            "The processor of this computer is too old",
        ),
        (
            |w| w.tls = Some(|| TlsFailed::UnknownAuthority),
            "failed",
            "The certificate of orders.internal is not signed by a known authority.",
            "not signed by a known authority",
        ),
        (
            |w| w.tls = Some(|| TlsFailed::NotOffered),
            "failed",
            "orders.internal offers no TLS. Nothing was sent.",
            "offers no TLS",
        ),
    ];
    for (set, outcome, detail, said) in cases {
        let w = orders(json!({}));
        set(&mut w.way());
        let ran = w.query(&[]);
        assert_eq!(ran.code, 255);
        assert!(ran.err.starts_with("yard query: orders: "), "{}", ran.err);
        assert!(ran.err.contains(said), "{}", ran.err);
        assert_eq!(w.outcomes(), pairs(&[(outcome, detail)]));
        assert!(w.all("login").is_empty());
    }
}

#[test]
fn the_server_on_the_way_is_named() {
    let through = json!({"through": "j-1"});
    let w = orders(through.clone());
    w.way().through = Some("Could not reach db1.internal.");
    let ran = w.query(&[]);
    assert_eq!(
        ran.err,
        "yard query: orders goes through db1: Could not reach db1.internal.\n"
    );

    let w = orders(through);
    w.way().broke =
        Some("db1 did not forward to orders.internal:5432. It does not allow forwarding, or cannot reach it.");
    w.database().login = Some(Failed::Closed);
    let ran = w.query(&[]);
    assert_eq!(ran.code, 255);
    assert!(
        ran.err
            .starts_with("yard query: orders: db1 did not forward"),
        "{}",
        ran.err
    );
}

#[test]
fn a_refused_login_is_reported_and_a_database_error_stays_here() {
    let w = orders(json!({}));
    w.database().login = Some(Failed::Refused);
    let ran = w.query(&[]);
    assert_eq!(ran.code, 255);
    assert_eq!(
        ran.err,
        "yard query: orders: The database refused the login.\n"
    );
    assert_eq!(w.outcomes(), pairs(&[("refused", "")]));

    let secret = Failed::Database {
        code: "3D000".into(),
        message: "database \"shop\u{1b}]0;x\" does not exist".into(),
    };
    for stage in ["login", "check"] {
        let w = orders(json!({}));
        if stage == "login" {
            w.database().login = Some(secret.clone());
        } else {
            w.database().due = Some(true);
            w.database().check = Err(secret.clone());
        }
        let ran = w.query(&[]);
        assert_eq!(ran.code, 255, "{stage}");
        assert!(ran
            .err
            .contains("3D000: database \"shop]0;x\" does not exist"));
        assert!(!ran.err.contains('\u{1b}'));
        assert!(w.all("statement").is_empty());
        assert_eq!(w.outcomes().len(), 1);
        assert_eq!(w.outcomes()[0].0, "failed");
        assert!(!w.results()[0].to_string().contains("shop"), "{stage}");
    }
}

// ---------------------------------------------------------------- the check of the login

#[test]
fn a_check_runs_when_due_and_not_before() {
    let hours = |ago: i64| {
        let at = Utc::now() - chrono::Duration::hours(ago);
        json!({"access": {"checked_at": at, "reads_only": true}})
    };
    for (extra, checked) in [(json!({}), true), (hours(25), true), (hours(1), false)] {
        let w = orders(extra);
        w.database().due = None;
        assert_eq!(w.query(&[]).code, 0);
        assert_eq!(w.all("check").len(), usize::from(checked));
        // One `ok`, carrying `access` when it was checked, after the check.
        assert_eq!(w.outcomes(), pairs(&[("ok", "")]));
        assert_eq!(w.results()[0].get("access").is_some(), checked);
        let events = w.events();
        if checked {
            let at = |name: &str| events.iter().position(|e| e == name).unwrap();
            assert!(at("check") < at("servers.result"));
            assert!(at("servers.result") < at("statement"));
        }
    }
    // The try checks, due or not.
    let w = orders(hours(1));
    let ran = w.check();
    assert_eq!(
        (ran.code, ran.out.as_str()),
        (0, "orders: Reads only.\n"),
        "{}",
        ran.err
    );
    assert_eq!(w.all("check").len(), 1);
    assert!(w.all("statement").is_empty());
    assert_eq!(w.results()[0]["access"]["reads_only"], true);
}

#[test]
fn a_login_that_can_write_runs_no_statement() {
    for check in [false, true] {
        let w = orders(json!({}));
        w.database().due = Some(true);
        w.database().check = Ok(AccessReport {
            reads_only: false,
            findings: vec![
                "It may insert into \"t\u{1b}\".".into(),
                "It is a superuser.".into(),
            ],
        });
        let ran = if check { w.check() } else { w.query(&[]) };
        assert_eq!(ran.code, 255);
        assert!(
            ran.err.ends_with(
                "orders: This login can write: It may insert into \"t\"; It is a superuser. \
                 Use a login that can only read.\n"
            ),
            "{}",
            ran.err
        );
        assert!(w.all("statement").is_empty());
        assert_eq!(w.outcomes(), pairs(&[("ok", "")]));
        assert_eq!(w.results()[0]["access"]["reads_only"], false);
    }
}

#[test]
fn a_check_that_fails_claims_no_login() {
    let w = orders(json!({}));
    w.database().due = Some(true);
    w.database().check = Err(Failed::Protocol);
    let ran = w.query(&[]);
    assert_eq!(ran.code, 255);
    assert!(ran.err.contains("The login could not be checked"));
    assert_eq!(
        w.outcomes(),
        pairs(&[("failed", "yard: the login could not be checked")])
    );
    assert!(w.all("statement").is_empty());

    let w = orders(json!({}));
    w.database().due = Some(true);
    w.database().check_never = true;
    let ran = w.query(&["--timeout", "1"]);
    assert_eq!(ran.code, 255, "{}", ran.err);
    assert_eq!(w.outcomes().len(), 1);
    assert_eq!(w.outcomes()[0].0, "failed");
    assert!(w.all("statement").is_empty());
}

#[test]
fn a_database_that_needs_the_owner_is_not_tried() {
    let needs = |kind: &str| json!({"state": "needs_you", "problem": {"kind": kind, "text": "The words of Core."}});
    let written = json!({"access": {"checked_at": Utc::now(), "reads_only": false,
        "findings": ["It is a superuser."]}});
    for extra in [needs("refused"), needs("can_write"), written] {
        for check in [false, true] {
            let w = orders(extra.clone());
            let ran = if check { w.check() } else { w.query(&[]) };
            assert_eq!(ran.code, 255);
            assert!(w.events().is_empty(), "{:?}", w.events());
        }
    }
    for kind in ["host_key_new", "host_key_changed"] {
        let w = orders(needs(kind));
        assert_eq!(w.query(&[]).code, 255);
        assert!(w.events().is_empty());
        assert_eq!(w.check().code, 0);
    }
}

// ---------------------------------------------------------------- what the agent gives

#[test]
fn the_agents_limits_only_lower_the_owners() {
    let limits = json!({"limits": {"seconds": 20, "rows": 100}});
    for (args, seconds, rows) in [
        (&[][..], 20, 100),
        (&["--rows", "5", "--timeout", "7"][..], 7, 5),
        (&["--rows", "500", "--timeout", "600"][..], 20, 100),
    ] {
        let w = orders(limits.clone());
        assert_eq!(w.query(args).code, 0);
        assert_eq!(w.all("login")[0]["seconds"], seconds);
        assert_eq!(w.all("statement")[0]["rows"], rows);
    }
    for args in [["--rows", "0"], ["--timeout", "0"]] {
        let w = orders(limits.clone());
        let ran = w.query(&args);
        assert_eq!(ran.code, 255);
        assert!(ran.err.contains("at least 1"), "{}", ran.err);
        assert!(w.events().is_empty());
    }
}

#[test]
fn a_statement_may_begin_with_a_hyphen() {
    let args = parsed(&["orders", "-- why\nSELECT 1", "--rows", "3"]);
    assert_eq!(args.statement.as_deref(), Some("-- why\nSELECT 1"));
    assert_eq!(args.rows, Some(3));
}

#[test]
fn the_statement_comes_from_stdin_when_left_out() {
    let w = orders(json!({}));
    assert_eq!(w.run(parsed(&["ORDERS"]), b"SELECT 2\n").code, 0);
    assert_eq!(w.all("statement")[0]["text"], "SELECT 2\n");

    let w = orders(json!({}));
    let mut large = b"SELECT '".to_vec();
    large.resize(2 << 20, b'x');
    let ran = w.run(parsed(&["orders"]), &large);
    assert_eq!(ran.code, 255);
    assert!(ran.err.contains("longer than 1 MB"), "{}", ran.err);
    assert!(w.events().is_empty());

    let ran = w.run(parsed(&["orders"]), b"SELECT '\xff'");
    assert!(ran.err.contains("UTF-8"), "{}", ran.err);
}

#[test]
fn a_statement_that_does_not_read_connects_to_nothing() {
    for (extra, statement, said) in [
        (json!({}), "DO $$ $$", "DO is not one of SELECT"),
        (
            json!({"protocol": "mongodb"}),
            "{\"insert\": \"t\"}",
            "yard query: orders: ",
        ),
    ] {
        let w = orders(extra);
        let ran = w.run(parsed(&["orders", statement]), b"");
        assert_eq!(ran.code, 255);
        assert!(ran.err.contains(said), "{}", ran.err);
        assert!(w.events().is_empty());
    }
}

// ---------------------------------------------------------------- how a call ends

#[test]
fn exit_codes_tell_a_wrong_statement_from_a_database_that_cannot_be_used() {
    let w = orders(json!({}));
    w.database().answer = Answer::Fails(Failed::Database {
        code: "42P01".into(),
        message: "relation \"t\"\u{1b}[2J does not exist".into(),
    });
    let ran = w.query(&[]);
    assert_eq!(ran.code, 1);
    assert_eq!(ran.err, "42P01: relation \"t\"[2J does not exist\n");
    assert_eq!(ran.out, "");
    assert_eq!(w.outcomes(), pairs(&[("ok", "")]));

    let w = orders(json!({}));
    w.database().answer = Answer::Fails(Failed::Timeout);
    let ran = w.query(&[]);
    assert_eq!(
        (ran.code, ran.err.as_str()),
        (1, "Stopped after 30 seconds.\n")
    );

    let w = orders(json!({}));
    w.database().answer = Answer::Fails(Failed::Closed);
    assert_eq!(w.query(&[]).code, 255);
}

#[test]
fn the_time_limit_ends_the_call() {
    for through in [false, true] {
        let w = orders(match through {
            true => json!({"tls": {"mode": "none"}, "through": "j-1"}),
            false => json!({}),
        });
        w.database().answer = Answer::Never;
        let began = Instant::now();
        let ran = w.query(&["--timeout", "1"]);
        assert!(began.elapsed() < Duration::from_secs(9));
        assert_eq!(
            (ran.code, ran.err.as_str()),
            (1, "Stopped after 1 second.\n")
        );
        if through {
            // `ssh` does not stay, though the database's thread still waits.
            assert_eq!(w.all("tunnel ended").len(), 1);
        } else {
            let mut far = w.way().far.pop().unwrap();
            patient(&far, Duration::from_secs(1));
            let mut sent = [0; 16];
            far.read_exact(&mut sent).expect("a cancel was sent");
            assert_eq!(sent[..8], [0, 0, 0, 16, 4, 210, 22, 46]);
            assert_eq!(sent[8..], [0, 0, 0, 7, 0, 0, 0, 9]);
            // Verified as the first connection was.
            assert_eq!(w.all("tls").len(), 2);
        }
    }
}

#[test]
fn a_connection_that_never_answers_is_ended_in_time() {
    let aws = json!({"auth": "aws_sso", "aws": {"profile": "admin", "region": "eu-west-1"}});
    for (hangs, extra) in [("token", aws), ("direct", json!({})), ("tls", json!({}))] {
        let w = orders(extra);
        w.way().hangs = hangs;
        let began = Instant::now();
        let ran = w.query(&["--timeout", "1"]);
        assert!(began.elapsed() < Duration::from_secs(9), "{hangs}");
        assert_eq!(ran.code, 255, "{hangs}");
        assert_eq!(ran.err, "yard query: orders: No answer in 1 second.\n");
        assert_eq!(w.all("aws ended").len(), 1);
        assert_eq!(w.outcomes()[0].0, "failed");
        assert!(w.all("statement").is_empty());
    }
}

#[test]
fn a_server_that_has_not_logged_in_in_time_is_named() {
    let w = orders(json!({"through": "j-1"}));
    w.way().hangs = "tls";
    w.way().broke = Some("orders goes through db1: db1 has not logged in yet.");
    let ran = w.query(&["--timeout", "1"]);
    assert_eq!(ran.code, 255);
    assert_eq!(
        ran.err,
        "yard query: orders goes through db1: db1 has not logged in yet.\n"
    );
}

#[test]
fn a_changed_server_on_the_way_ends_the_call() {
    let w = orders(json!({"through": "j-1"}));
    w.database().answer = Answer::Never;
    let core = w.core.clone();
    let change = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(500));
        core.lock().unwrap().servers[1]["revision"] = json!(2);
    });
    let ran = w.query(&["--timeout", "20"]);
    change.join().unwrap();
    assert!(ran.err.contains("removed or changed"), "{}", ran.err);
    assert_eq!(w.all("tunnel ended").len(), 1);
}

#[test]
fn a_removed_or_revised_database_ends_the_call() {
    for revised in [false, true] {
        let w = orders(json!({}));
        w.database().answer = Answer::Never;
        let core = w.core.clone();
        let change = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(500));
            let mut core = core.lock().unwrap();
            match revised {
                true => core.servers[0]["revision"] = json!(4),
                false => drop(core.servers.remove(0)),
            }
        });
        let ran = w.query(&[]);
        change.join().unwrap();
        assert_eq!(ran.code, 255);
        assert!(ran.err.contains("removed or changed"), "{}", ran.err);
    }
}

#[test]
fn a_signal_ends_the_call() {
    let w = orders(json!({}));
    w.database().answer = Answer::Never;
    let signal = w.signal.clone();
    let told = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(300));
        signal.store(true, Ordering::SeqCst);
    });
    let ran = w.query(&[]);
    told.join().unwrap();
    assert_eq!(ran.code, 255);
    assert!(ran.err.contains("Told to end"), "{}", ran.err);
}

#[test]
fn a_transaction_that_is_refused_is_no_wrong_statement() {
    let w = orders(json!({}));
    w.database().begin = Some(Failed::Database {
        code: "55000".into(),
        message: "no".into(),
    });
    let ran = w.query(&[]);
    assert_eq!(ran.code, 255, "{}", ran.err);
    assert!(
        ran.err.starts_with("yard query: orders: ") && ran.err.contains("55000: no"),
        "{}",
        ran.err
    );
    assert!(w.all("statement").is_empty());
}

#[test]
fn a_report_under_way_is_waited_for() {
    let w = orders(json!({}));
    w.database().login = Some(Failed::Refused);
    w.core().slow_result = Duration::from_millis(800);
    let (log, signal) = (w.log.clone(), w.signal.clone());
    let told = std::thread::spawn(move || {
        let asked = || {
            log.lock()
                .unwrap()
                .iter()
                .any(|e| e["event"] == "servers.result")
        };
        while !asked() {
            std::thread::sleep(Duration::from_millis(10));
        }
        signal.store(true, Ordering::SeqCst);
    });
    w.query(&[]);
    told.join().unwrap();
    assert_eq!(w.all("result answered").len(), 1);
}

/// Waits so long for what `yard` sends. macOS refuses that with EINVAL once the other end is
/// closed; then a read ends by itself, after what was sent before.
fn patient(far: &UnixStream, limit: Duration) {
    if let Err(error) = far.set_read_timeout(Some(limit)) {
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput, "{error}");
    }
}

#[test]
fn a_cancel_is_never_sent_without_the_certificate() {
    let w = orders(json!({}));
    w.way().unshown = true;
    w.database().answer = Answer::Never;
    assert_eq!(w.query(&["--timeout", "1"]).code, 1);
    let mut far = w.way().far.pop().unwrap();
    patient(&far, Duration::from_millis(300));
    let mut sent = Vec::new();
    let _ = far.read_to_end(&mut sent);
    assert!(sent.is_empty(), "{sent:?}");
}

#[test]
fn a_forward_that_fails_when_the_time_is_up_names_the_database() {
    let w = orders(json!({"through": "j-1"}));
    w.way().hangs = "tls";
    w.way().broke = Some("db1 did not forward to orders.internal:5432.");
    let ran = w.query(&["--timeout", "1"]);
    assert_eq!(
        ran.err,
        "yard query: orders: db1 did not forward to orders.internal:5432.\n"
    );
}

// ---------------------------------------------------------------- the real binary

/// A database behind a server whose `ssh` is a stand-in that is the database too.
fn behind_a_fake_ssh() -> World {
    orders(json!({"through": "j-1", "tls": {"mode": "none"},
        "access": {"checked_at": Utc::now(), "reads_only": true}}))
}

impl World {
    fn real(&self, statement: &str) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_yard"));
        command
            .args(["query", "orders", statement])
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("SWITCHYARD_SOCKET", &self.socket)
            .env("SWITCHYARD_SESSION_ID", "agent-1")
            .env(
                "SWITCHYARD_SSH",
                concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/fake-pg-ssh.py"),
            )
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        command
    }
}

#[cfg(target_os = "linux")]
#[test]
fn an_answer_that_cannot_be_written_is_said() {
    let w = behind_a_fake_ssh();
    let out = w.real("SELECT 1").output().unwrap();
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(out.stdout.starts_with(b"v\nxxx"));

    let full = std::fs::OpenOptions::new()
        .write(true)
        .open("/dev/full")
        .unwrap();
    let out = w.real("SELECT 1").stdout(full).output().unwrap();
    assert_eq!(out.status.code(), Some(255));
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(
        said.starts_with("yard query: orders: The answer could not be written: "),
        "{said}"
    );
}

#[test]
fn a_yard_whose_reader_stopped_can_be_ended() {
    for signal in [libc::SIGINT, libc::SIGTERM] {
        let w = behind_a_fake_ssh();
        let mut child = w.real("SELECT big").spawn().unwrap();
        let mut first = [0; 1];
        child
            .stdout
            .as_mut()
            .unwrap()
            .read_exact(&mut first)
            .unwrap();
        std::thread::sleep(Duration::from_millis(300));
        // SAFETY: a signal to our own child.
        unsafe { libc::kill(child.id() as libc::pid_t, signal) };
        let end = Instant::now() + Duration::from_secs(5);
        while child.try_wait().unwrap().is_none() {
            if Instant::now() > end {
                let _ = child.kill();
                let _ = child.wait();
                panic!("yard did not end");
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

// ---------------------------------------------------------------- the output

fn printed(table: Table) -> String {
    let mut out = Vec::new();
    table.finish(&mut out).unwrap();
    String::from_utf8(out).unwrap()
}

fn filled(json: bool, hide: &[&str], columns: &[&str], rows: &[&[Option<&[u8]>]]) -> String {
    let hide: Vec<String> = hide.iter().map(|h| h.to_string()).collect();
    let mut table = Table::new(json, &hide);
    let columns: Vec<String> = columns.iter().map(|c| c.to_string()).collect();
    table.columns(&columns);
    for row in rows {
        assert_eq!(table.row(row), Go::More);
    }
    printed(table)
}

#[test]
fn output_is_tabs_with_escapes() {
    let out = filled(
        false,
        &[],
        &["a", "b"],
        &[&[Some(b"x\ty\nz\\"), None], &[Some(b""), Some(b"\xff\x00")]],
    );
    assert_eq!(out, "a\tb\nx\\ty\\nz\\\\\t\\N\n\t\\xff00\n");
}

#[test]
fn json_is_one_object_a_line() {
    let out = filled(
        true,
        &[],
        &["n", "n", "s"],
        &[&[Some(b"1"), None, Some(b"a\"\n")]],
    );
    assert_eq!(out, "{\"n\":\"1\",\"n\":null,\"s\":\"a\\\"\\n\"}\n");

    let mut table = Table::new(true, &[]);
    table.document(&doc! {"z": 1, "a": {"y": [true, "t"], "b": 2.5}});
    table.document(&doc! {});
    assert_eq!(
        printed(table),
        "{\"z\":1,\"a\":{\"y\":[true,\"t\"],\"b\":2.5}}\n{}\n"
    );
}

#[test]
fn the_columns_of_documents_are_the_keys_of_all() {
    let mut table = Table::new(false, &[]);
    table.document(&doc! {"b": "one\ttwo", "a": {"k": 1}});
    table.document(&doc! {"c": bson::Bson::Null, "a": [1, 2]});
    assert_eq!(
        printed(table),
        "b\ta\tc\none\\ttwo\t{\"k\":1}\t\\N\n\\N\t[1,2]\t\\N\n"
    );
}

#[test]
fn long_values_and_the_whole_are_cut_and_said() {
    let long = "é".repeat(2001);
    let out = filled(false, &[], &["a"], &[&[Some(long.as_bytes())]]);
    assert_eq!(out, format!("a\n{}…\n", "é".repeat(2000)));

    let value = "x".repeat(2000);
    let mut table = Table::new(false, &[]);
    table.columns(&["a".into()]);
    while table.row(&[Some(value.as_bytes())]) == Go::More {}
    assert!(table.cut());
    let out = printed(table);
    assert!(out.len() <= 1 << 20 && out.len() > (1 << 20) - 3000);

    // Many keys that the other rows lack make the table large too.
    let mut table = Table::new(false, &[]);
    let mut n = 0;
    loop {
        let mut document = bson::Document::new();
        document.insert(format!("k{n}"), "v");
        n += 1;
        if table.document(&document) == Go::Stop {
            break;
        }
        assert!(n < 100_000);
    }
    assert!(table.cut() && printed(table).len() <= 1 << 20);

    let w = orders(json!({}));
    let value: &'static str = Box::leak("x".repeat(2000).into_boxed_str());
    w.database().answer = Answer::Rows(vec![vec![Some(value), None]; 600], false);
    let ran = w.query(&[]);
    assert_eq!((ran.code, ran.err.as_str()), (0, "Cut at 1 MB.\n"));

    let w = orders(json!({}));
    w.database().answer = Answer::Rows(vec![vec![Some("1"), None]; 2], true);
    let ran = w.query(&[]);
    assert_eq!(ran.err, "2 rows shown; there are more.\n");
}

#[test]
fn hidden_columns_are_hidden_by_name_at_any_depth() {
    let out = filled(false, &["*mail"], &["id", "EMail"], &[&[Some(b"1"), None]]);
    assert_eq!(out, "id\tEMail\n1\t[hidden]\n");

    for json in [true, false] {
        let mut table = Table::new(json, &["phone".into(), "*name*".into()]);
        table.document(
            &doc! {"a": [{"phone": "123", "keep": "k"}], "Username": {"x": "s3"},
            "b": {"c": {"phone": 456}}},
        );
        let out = printed(table);
        assert!(!out.contains("123") && !out.contains("456") && !out.contains("s3"));
        assert_eq!(out.matches("[hidden]").count(), 3, "{out}");
        assert!(out.contains("keep"));
    }

    let w = orders(json!({"hide": ["email"]}));
    assert_eq!(w.query(&[]).out, "id\temail\n1\t[hidden]\n");
}

#[test]
fn a_hidden_name_is_a_key_a_path_or_a_part_of_a_flat_key() {
    for json in [true, false] {
        let mut table = Table::new(json, &["customer.email".into()]);
        table.document(&doc! {"customer": {"email": "s1", "id": "k1"},
        "list": [{"customer.email": "s2"}], "email": "k2"});
        table.document(&doc! {"customer": [{"email": "s3"}]});
        let out = printed(table);
        assert!(
            !out.contains("s1") && !out.contains("s2") && !out.contains("s3"),
            "{out}"
        );
        assert!(out.contains("k1") && out.contains("k2"), "{out}");

        let mut table = Table::new(json, &["email".into()]);
        table.document(&doc! {"customer.email": "s4", "a": {"old.email.x": "s5"}, "emails": "k3"});
        let out = printed(table);
        assert!(
            !out.contains("s4") && !out.contains("s5") && out.contains("k3"),
            "{out}"
        );
    }
    let out = filled(false, &["email"], &["c.email"], &[&[Some(b"s6")]]);
    assert_eq!(out, "c.email\n[hidden]\n");
}

#[test]
fn a_distinct_of_a_hidden_key_hides_its_values() {
    for (hide, key, values, secret) in [
        ("email", "email", json!(["s1", "s2"]), true),
        ("customer.email", "customer.email", json!(["s1"]), true),
        ("email", "customer.email", json!(["s1"]), true),
        ("customer.email", "customer", json!([{"email": "s1"}]), true),
        ("email", "state", json!(["s1"]), false),
    ] {
        let w = orders(json!({"protocol": "mongodb", "hide": [hide]}));
        let values: Vec<bson::Bson> = serde_json::from_value(values).unwrap();
        w.database().answer = Answer::Documents(vec![doc! {"values": values}]);
        let command = json!({"distinct": "t", "key": key}).to_string();
        let ran = w.run(parsed(&["orders", &command]), b"");
        assert_eq!(ran.code, 0, "{}", ran.err);
        assert_eq!(!ran.out.contains("s1"), secret, "{hide} {key}: {}", ran.out);
    }
}

#[test]
fn control_characters_never_reach_the_terminal() {
    let dirty = "a\u{1b}\u{7}\r\u{7f}\u{9b}b";
    for json in [false, true] {
        let out = filled(json, &[], &[dirty], &[&[Some(dirty.as_bytes())]]);
        let mut table = Table::new(json, &[]);
        table.document(&doc! {dirty: {dirty: [dirty]}});
        for out in [out, printed(table)] {
            assert!(
                out.chars()
                    .all(|c| !c.is_control() || c == '\n' || c == '\t'),
                "{out:?}"
            );
            assert!(out.contains("ab"));
        }
    }
}

// ---------------------------------------------------------------- connect and the list

#[test]
fn connect_sends_a_database_to_query_and_says_so_without_check() {
    let w = orders(json!({"state": "needs_you",
        "problem": {"kind": "refused", "text": "The database refused the login."}}));
    let out = w.command(&["connect", "orders"]);
    assert_eq!(out.status.code(), Some(255));
    assert_eq!(
        String::from_utf8_lossy(&out.stderr),
        "yard connect: orders is a database. Use `yard query orders`.\n"
    );
    let out = w.command(&["connect", "orders", "--check"]);
    assert_eq!(out.status.code(), Some(255));
    assert!(String::from_utf8_lossy(&out.stderr).contains("The database refused the login."));
}

#[test]
fn query_says_so_for_a_server() {
    let w = orders(json!({}));
    let ran = w.run(parsed(&["db1", "SELECT 1"]), b"");
    assert_eq!(ran.code, 255);
    assert_eq!(
        ran.err,
        "yard query: db1 is a server. Use `yard connect db1`.\n"
    );
    let ran = w.run(parsed(&["gone", "SELECT 1"]), b"");
    assert!(ran.err.contains("there is no server named gone"));
}

#[test]
fn the_list_names_a_database_and_its_state() {
    let w = world(vec![
        server(json!({"access": {"checked_at": Utc::now(), "reads_only": true}})),
        server(
            json!({"name": "events", "protocol": "mongodb", "database": "ev",
            "user": "reader", "state": "new"}),
        ),
    ]);
    let mut out = Vec::new();
    yard::servers::list(&w.ctx(), "agent-1", false, &mut out).unwrap();
    assert_eq!(
        String::from_utf8(out).unwrap(),
        "orders  Postgres  agent_ro@orders.internal / shop  Reads only\n\
         events  MongoDB   reader@orders.internal / ev      Not tried yet\n"
    );
}
