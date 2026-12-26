//! `yard servers`, `yard connect` and the two helpers, against a small stand-in Core on a
//! temporary socket and a stand-in `ssh` (tests/fixtures/fake-ssh.sh). No real `ssh` is started.

use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use switchyard_proto::Server;
use yard::connect::{outcome, ssh_command, time_limit};

const PASSWORD: &str = "test-pw-Zr8!q";
const ATTEMPT: &str = "0123456789abcdef0123456789abcdef";

fn server(extra: Value) -> Value {
    let mut server = json!({"id": "s-1", "name": "db1", "protocol": "ssh",
        "address": "db1.internal", "auth": "password", "has_secret": true,
        "host_key": {"state": "accepted"}, "state": "ready", "revision": 3});
    for (key, value) in extra.as_object().unwrap() {
        server[key] = value.clone();
    }
    server
}

fn typed(extra: Value) -> Server {
    serde_json::from_value(server(extra)).unwrap()
}

/// What the stand-in Core does.
#[derive(Default)]
struct Behaviour {
    servers: Vec<Value>,
    /// How long the key store takes.
    slow_secret: Duration,
    /// `servers.host_key` with a key gets no answer.
    no_key_answer: bool,
    /// When set, what every call answers.
    broken: Option<(i64, &'static str)>,
    /// Calls are read and the connection is closed without an answer.
    silent: bool,
}

struct World {
    dir: tempfile::TempDir,
    socket: PathBuf,
    requests: Arc<Mutex<Vec<Value>>>,
    core: Arc<Mutex<Behaviour>>,
}

/// A Core that knows the four methods of `yard`.
fn world(servers: Vec<Value>) -> World {
    let dir = tempfile::Builder::new()
        .prefix("yc")
        .tempdir_in("/tmp")
        .unwrap();
    let socket = dir.path().join("c.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    let requests = Arc::new(Mutex::new(Vec::new()));
    let core = Arc::new(Mutex::new(Behaviour {
        servers,
        ..Behaviour::default()
    }));
    let (log, held) = (requests.clone(), core.clone());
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
            log.lock().unwrap().push(request.clone());
            let core = held.lock().unwrap();
            let asked = request["method"].as_str().unwrap();
            let with_key = request["params"].get("key").is_some();
            if core.silent || (core.no_key_answer && asked == "servers.host_key" && with_key) {
                continue;
            }
            if asked == "servers.secret" {
                std::thread::sleep(core.slow_secret);
            }
            let id = &request["id"];
            let logged_in = log.lock().unwrap().iter().rev().skip(1).any(|r| {
                r["method"] == "servers.result"
                    && r["params"]["outcome"] == "ok"
                    && r["params"]["attempt"] == request["params"]["attempt"]
            });
            // The secret is given once for an attempt.
            let asked_before = log.lock().unwrap().iter().rev().skip(1).any(|r| {
                r["method"] == "servers.secret"
                    && r["params"]["attempt"] == request["params"]["attempt"]
            });
            let answered = match core.broken {
                Some(error) => Err(error),
                None if request["method"] == "servers.secret" && asked_before => {
                    Err((-32004, "given already"))
                }
                None => answer(&request, &core.servers, logged_in),
            };
            let out = match answered {
                Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
                Err((code, message)) => {
                    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
                }
            };
            let _ = writeln!(writer, "{out}");
        }
    });
    World {
        dir,
        socket,
        requests,
        core,
    }
}

fn answer(
    request: &Value,
    servers: &[Value],
    logged_in: bool,
) -> Result<Value, (i64, &'static str)> {
    Ok(match request["method"].as_str().unwrap() {
        "servers.list" => json!({"servers": servers, "protocols": ["ssh", "rdp"],
            "computer": "this computer", "secret_store": "KWallet", "usable": true}),
        "servers.secret" => json!({"secret": PASSWORD}),
        "servers.host_key" if request["params"].get("key").is_some() => {
            json!({"lines": ["[h.example]:2222 ssh-ed25519 AAAAaccepted"]})
        }
        "servers.host_key" => json!({"lines": []}),
        "servers.result" => json!({"logged_in": logged_in}),
        _ => return Err((-32601, "method not found")),
    })
}

impl World {
    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    fn write(&self, name: &str, content: &str) {
        std::fs::write(self.path(name), content).unwrap();
    }

    fn read(&self, name: &str) -> String {
        std::fs::read_to_string(self.path(name)).unwrap_or_default()
    }

    fn ssh_started(&self) -> bool {
        self.path("args").exists()
    }

    fn core(&self) -> std::sync::MutexGuard<'_, Behaviour> {
        self.core.lock().unwrap()
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_yard"));
        cmd.args(args)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", self.dir.path())
            .env("SWITCHYARD_SOCKET", &self.socket)
            .env("SWITCHYARD_SESSION_ID", "agent-1")
            .env(
                "SWITCHYARD_SSH",
                Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/fake-ssh.sh"),
            )
            .env("FAKE_SSH_DIR", self.dir.path())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        cmd
    }

    fn yard(&self, args: &[&str]) -> Output {
        self.command(args).output().unwrap()
    }

    /// `(outcome, detail)` of every `servers.result`.
    fn results(&self) -> Vec<(String, Value)> {
        self.calls("servers.result")
            .iter()
            .map(|r| {
                let outcome = r["outcome"].as_str().unwrap().to_string();
                (outcome, r["detail"].clone())
            })
            .collect()
    }

    fn connect(&self) -> Output {
        self.yard(&["connect", "db1", "--", "true"])
    }

    fn calls(&self, method: &str) -> Vec<Value> {
        self.requests
            .lock()
            .unwrap()
            .iter()
            .filter(|r| r["method"] == method)
            .map(|r| r["params"].clone())
            .collect()
    }
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn finish(mut child: Child, limit: Duration) -> Output {
    let end = Instant::now() + limit;
    while child.try_wait().unwrap().is_none() {
        if Instant::now() > end {
            let _ = child.kill();
            panic!("yard did not end");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    child.wait_with_output().unwrap()
}

fn wait_for(what: impl Fn() -> bool) {
    let end = Instant::now() + Duration::from_secs(10);
    while !what() {
        assert!(Instant::now() < end, "it did not happen");
        std::thread::sleep(Duration::from_millis(20));
    }
}

// ---------------------------------------------------------------- the command line of ssh

const COMMON: &[&str] = &[
    // First, or ssh stops at an option it does not know, ours or the configuration's.
    "IgnoreUnknown=*",
    "StrictHostKeyChecking=yes",
    "UserKnownHostsFile=/dev/null",
    "GlobalKnownHostsFile=/dev/null",
    "KnownHostsCommand=\"/opt/s y/100%/yard\" servers host-key s-1 \
     0123456789abcdef0123456789abcdef %H %t %K",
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
    "LocalCommand='/opt/s y/100%%/yard' servers logged-in s-1 0123456789abcdef0123456789abcdef",
    "RemoteCommand=none",
    "LogLevel=ERROR",
    "AddKeysToAgent=no",
    "ForkAfterAuthentication=no",
    "SessionType=default",
    "StdinNull=no",
    "HostKeyAlgorithms=-*-cert-v01@openssh.com",
];

fn strings(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}

fn options(list: &[&str]) -> Vec<String> {
    list.iter()
        .flat_map(|o| ["-o".to_string(), o.to_string()])
        .collect()
}

#[test]
fn the_command_is_the_one_of_the_contract() {
    let yard = Path::new("/opt/s y/100%/yard");
    let cases = [
        (
            json!({"auth": "password"}),
            options(&[
                "BatchMode=no",
                "PasswordAuthentication=yes",
                "KbdInteractiveAuthentication=yes",
                "PubkeyAuthentication=no",
                "PreferredAuthentications=password,keyboard-interactive",
            ]),
            true,
        ),
        (
            json!({"auth": "key_file", "key_file": "~/.ssh/id deploy"}),
            [
                strings(&["-i", "~/.ssh/id deploy"]),
                options(&[
                    "IdentitiesOnly=yes",
                    "BatchMode=no",
                    "PubkeyAuthentication=yes",
                    "PreferredAuthentications=publickey",
                ]),
            ]
            .concat(),
            true,
        ),
        (json!({"auth": "own"}), options(&["BatchMode=yes"]), false),
    ];
    for (auth, login, helper) in cases {
        for (with_port, port, user_and_port) in [
            (false, json!(null), vec![]),
            (true, json!(2222), strings(&["-p", "2222", "-l", "deploy"])),
        ] {
            for (terminal, t) in [(false, "-T"), (true, "-t")] {
                let mut fields = auth.clone();
                if with_port {
                    fields["port"] = port.clone();
                    fields["user"] = json!("deploy");
                }
                let words = strings(&["ls", "-l", "a b"]);
                let got = ssh_command(&typed(fields), ATTEMPT, yard, &words, terminal).unwrap();
                let mut common = options(COMMON);
                if cfg!(target_os = "macos") {
                    let at = common
                        .iter()
                        .position(|a| a == "AddKeysToAgent=no")
                        .unwrap();
                    common.splice(at + 1..at + 1, options(&["UseKeychain=no"]));
                }
                let want = [
                    common,
                    login.clone(),
                    user_and_port.clone(),
                    strings(&[t, "--", "db1.internal"]),
                    words,
                ]
                .concat();
                assert_eq!(got.args, want);
                let env: Vec<(&str, &str)> = got
                    .env
                    .iter()
                    .map(|(k, v)| (k.as_str(), v.as_str()))
                    .collect();
                let mut wanted_env = vec![
                    ("SHELL", "/bin/sh".to_string()),
                    ("SWITCHYARD_SERVERS_REVISION", "3".to_string()),
                ];
                if helper {
                    wanted_env.extend([
                        ("SSH_ASKPASS", "/opt/s y/100%/yard".to_string()),
                        ("SSH_ASKPASS_REQUIRE", "force".to_string()),
                        ("SWITCHYARD_ASKPASS", format!("s-1:{ATTEMPT}")),
                    ]);
                }
                let wanted_env: Vec<(&str, &str)> =
                    wanted_env.iter().map(|(k, v)| (*k, v.as_str())).collect();
                assert_eq!(env, wanted_env);
            }
        }
    }
}

#[test]
fn nothing_of_a_server_becomes_an_option() {
    let yard = Path::new("/usr/bin/yard");
    for fields in [
        json!({"address": "-oProxyCommand=x"}),
        json!({"address": "user@host"}),
        json!({"address": "a b"}),
        json!({"address": ""}),
        json!({"user": "-x"}),
        json!({"user": "-l root"}),
        json!({"port": 0}),
        json!({"auth": "key_file", "key_file": "-F/x"}),
        json!({"auth": "key_file", "key_file": "-i"}),
        json!({"auth": "key_file", "key_file": "/k/${HOME}"}),
        json!({"auth": "key_file", "key_file": "/k/%d"}),
        json!({"auth": "key_file"}),
        json!({"auth": "token"}),
        json!({"id": "-x"}),
        json!({"id": "a b"}),
        json!({"id": "x;rm"}),
        json!({"protocol": "rdp"}),
    ] {
        let said = ssh_command(&typed(fields.clone()), ATTEMPT, yard, &[], false);
        assert!(said.is_err(), "{fields}");
    }
    let good = typed(json!({}));
    for yard in ["/a\"b/yard", "/a\nb/yard", "/a\\b/yard", "/a${X}/yard"] {
        assert!(
            ssh_command(&good, ATTEMPT, Path::new(yard), &[], false).is_err(),
            "{yard:?}"
        );
    }
    assert!(ssh_command(&good, "a b", yard, &[], false).is_err());
}

#[test]
fn a_server_core_should_never_answer_starts_no_ssh() {
    for fields in [
        json!({"address": "-oProxyCommand=x"}),
        json!({"user": "-x"}),
        json!({"auth": "key_file", "key_file": "-F/x"}),
    ] {
        let w = world(vec![server(fields)]);
        let out = w.connect();
        assert_eq!(out.status.code(), Some(255), "{}", stderr(&out));
        assert!(
            stderr(&out).starts_with("yard connect:"),
            "{}",
            stderr(&out)
        );
        assert!(!w.ssh_started());
    }
}

// ---------------------------------------------------------------- the secret

#[test]
fn a_secret_is_in_no_argument_and_no_variable() {
    let w = world(vec![server(json!({}))]);
    w.write("prompt", "u@db1.internal's password: ");
    let out = w.connect();
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    // It reached the pipe that ssh reads, and nothing else.
    assert_eq!(w.read("pipe"), format!("{PASSWORD}\n"));
    for place in ["args", "env"] {
        assert!(!w.read(place).contains(PASSWORD), "{place}");
    }
    assert!(!stdout(&out).contains(PASSWORD));
    assert!(!stderr(&out).contains(PASSWORD));
    assert!(w.read("env").contains("SSH_ASKPASS_REQUIRE=force"));
}

fn helper(w: &World, args: &[&str]) -> Output {
    w.command(args)
        .env("SWITCHYARD_ASKPASS", format!("s-1:{ATTEMPT}"))
        .env("SWITCHYARD_SERVERS_REVISION", "3")
        .output()
        .unwrap()
}

#[test]
fn the_helper_answers_only_through_core() {
    let w = world(vec![server(json!({}))]);
    let out = helper(&w, &["u@h's password: "]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(stdout(&out), format!("{PASSWORD}\n"));
    assert_eq!(
        w.calls("servers.secret"),
        [
            json!({"session_id": "agent-1", "id": "s-1", "revision": 3, "attempt": ATTEMPT,
            "prompt": "u@h's password: "})
        ]
    );

    w.core().broken = Some((-32004, "no"));
    let out = helper(&w, &["Password:"]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!((stdout(&out), stderr(&out)), (String::new(), String::new()));

    // With two arguments, or without the variable, `yard` is its usual self.
    let asked = w.calls("servers.secret").len();
    let out = helper(&w, &["servers", "--help"]);
    assert_eq!(out.status.code(), Some(0));
    assert!(stdout(&out).contains("servers"));
    let out = w.yard(&["Password:"]);
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(w.calls("servers.secret").len(), asked);
}

#[test]
fn a_second_question_ends_ssh_before_anything_is_sent() {
    let w = world(vec![server(json!({}))]);
    w.write("prompt", "u@db1.internal's password: ");
    w.write("second-prompt", "(u@db1.internal) Password: ");
    let out = w.connect();
    assert_eq!(w.read("pipe"), format!("{PASSWORD}\n"));
    assert!(!w.path("sent").exists(), "ssh went on");
    assert_eq!(out.status.code(), Some(255));
    assert_eq!(w.results(), [("refused".to_string(), Value::Null)]);
    assert_eq!(
        stderr(&out),
        "yard connect: db1 needs the user: the server refused the login. Wait for the user.\n"
    );
}

#[test]
fn a_jump_hosts_question_ends_the_jump_hosts_ssh() {
    let w = world(vec![server(json!({}))]);
    w.write("jump-prompt", "u@jump's password: ");
    let out = w.connect();
    assert!(!w.path("jump-sent").exists(), "the jump ssh went on");
    assert_eq!(w.read("jump-pipe"), "");
    // Core is not even asked: the jump host is not the server.
    assert!(w.calls("servers.secret").is_empty());
    assert_eq!(out.status.code(), Some(255));
    assert_eq!(
        w.results(),
        [(
            "failed".to_string(),
            json!("yard: the jump host asks for a password")
        )]
    );
    assert_eq!(
        stderr(&out),
        "Connection closed by UNKNOWN port 65535\n\
         yard connect: db1: the jump host asks for a password; only keys work on a jump host.\n"
    );
}

#[test]
fn the_helper_ends_no_other_process() {
    let w = world(vec![server(json!({}))]);
    w.core().broken = Some((-32004, "no"));
    let yard = env!("CARGO_BIN_EXE_yard");
    let mut other = Command::new("sleep").arg("30").spawn().unwrap();
    // The process that asks is a shell; what it names as `yard` is not above it, is the shell
    // itself, or is the whole system.
    for (named, notice) in [
        (other.id().to_string(), None),
        ("$$".to_string(), None),
        ("1".to_string(), None),
        ("x".to_string(), None),
        // A notice of `ssh`, such as to touch a security key, is no question for a secret.
        (std::process::id().to_string(), Some("none")),
    ] {
        let mut cmd = Command::new("sh");
        cmd.args([
            "-c",
            &format!("SWITCHYARD_ASKPASS_YARD={named} \"$0\" 'Password:'; echo alive $?"),
            yard,
        ])
        .env_clear()
        .env("SWITCHYARD_SOCKET", &w.socket)
        .env("SWITCHYARD_SESSION_ID", "agent-1")
        .env("SWITCHYARD_SERVERS_REVISION", "3")
        .env("SWITCHYARD_ASKPASS", format!("s-1:{ATTEMPT}"));
        if let Some(kind) = notice {
            cmd.env("SSH_ASKPASS_PROMPT", kind);
        }
        let out = cmd.output().unwrap();
        assert_eq!(stdout(&out), "alive 1\n", "{named}");
    }
    assert!(other.try_wait().unwrap().is_none());
    other.kill().unwrap();
    other.wait().unwrap();
}

#[test]
fn a_yes_no_question_is_answered_no() {
    let w = world(vec![server(json!({}))]);
    for prompt in [
        "The authenticity of host 'j' can't be established.\n\
         Are you sure you want to continue connecting (yes/no/[fingerprint])? ",
        "Are you sure you want to continue connecting (yes/no)? ",
    ] {
        let out = helper(&w, &[prompt]);
        assert_eq!(out.status.code(), Some(0));
        assert_eq!(stdout(&out), "no\n");
    }
    assert!(w.calls("servers.secret").is_empty());
}

#[test]
fn both_helpers_get_the_same_attempt() {
    let w = world(vec![server(json!({}))]);
    w.write("prompt", "u@h's password: ");
    let mut seen = Vec::new();
    for _ in 0..2 {
        w.requests.lock().unwrap().clear();
        let out = w.connect();
        assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
        let keys = w.calls("servers.host_key");
        let secrets = w.calls("servers.secret");
        assert_eq!((keys.len(), secrets.len()), (2, 1));
        let attempt = secrets[0]["attempt"].as_str().unwrap().to_string();
        assert_eq!(attempt.len(), 32, "{attempt}");
        assert!(attempt.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f')));
        assert!(keys.iter().all(|k| k["attempt"] == attempt.as_str()));
        assert!(keys
            .iter()
            .chain(&secrets)
            .all(|call| call["revision"] == 3));
        assert_eq!(w.calls("servers.result")[0]["attempt"], attempt.as_str());
        assert!(w
            .read("env")
            .contains(&format!("SWITCHYARD_ASKPASS=s-1:{attempt}\n")));
        seen.push(attempt);
    }
    assert_ne!(seen[0], seen[1]);
}

#[test]
fn the_host_key_helper_reports_and_prints() {
    let w = world(vec![server(json!({}))]);
    let out = w.connect();
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(w.read("lines-order"), "");
    assert_eq!(
        w.read("lines"),
        "[h.example]:2222 ssh-ed25519 AAAAaccepted\n"
    );
    let calls = w.calls("servers.host_key");
    assert_eq!(calls[0]["asked"], "[h.example]:2222");
    assert_eq!(calls[0].get("key_type"), None);
    assert_eq!(calls[0].get("key"), None);
    assert_eq!(calls[1]["key_type"], "ssh-ed25519");
    assert!(calls[1]["key"].as_str().unwrap().starts_with("AAAAC3"));

    // A Core that cannot be asked: nothing is printed and the code is 0.
    w.core().broken = Some((-32004, "no"));
    let out = w.yard(&["servers", "host-key", "s-1", ATTEMPT, "h", "NONE", "NONE"]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!((stdout(&out), stderr(&out)), (String::new(), String::new()));
}

// ---------------------------------------------------------------- how it ends

#[test]
fn exit_codes_come_through() {
    let w = world(vec![server(json!({}))]);
    for code in [0, 7, 254] {
        w.write("logs-in", "");
        w.write("behave", &format!("exit {code}\n"));
        let out = w.connect();
        assert_eq!(out.status.code(), Some(code), "{}", stderr(&out));
        assert_eq!(stderr(&out), "");
        let last = w.calls("servers.result").pop().unwrap();
        assert_eq!(last["outcome"], "ok");
        assert_eq!(last["revision"], 3);
    }
    std::fs::remove_file(w.path("logs-in")).unwrap();
    w.write(
        "behave",
        "echo 'ssh: connect to host db1.internal port 22: Connection refused' >&2; exit 255\n",
    );
    let out = w.connect();
    assert_eq!(out.status.code(), Some(255));
    assert!(
        stderr(&out).contains(
            "yard connect: db1: Could not reach db1.internal: nothing answers on port 22."
        ),
        "{}",
        stderr(&out)
    );
    let last = w.calls("servers.result").pop().unwrap();
    assert_eq!(
        (&last["outcome"], &last["detail"]),
        (&json!("unreachable"), &json!("refused"))
    );
}

#[test]
fn how_a_login_ended_is_told_apart() {
    let table: &[(i32, &str, &str, Option<&str>)] = &[
        (0, "", "ok", None),
        (7, "u@h: Permission denied (publickey).\n", "ok", None),
        // LogLevel=ERROR hides "Connection closed by": a silent 255 is no login.
        (255, "", "failed", Some("ssh ended with 255")),
        (
            255,
            "tester@127.0.0.1: Permission denied (publickey,password,keyboard-interactive).\n",
            "refused",
            None,
        ),
        (
            255,
            "Received disconnect from 10.0.0.1 port 22:2: Too many authentication failures\n\
             Disconnected from 10.0.0.1 port 22\n",
            "refused",
            None,
        ),
        // Said by a jump host: the line of the connection to the server itself follows.
        (
            255,
            "Received disconnect from 10.0.0.9 port 22:2: Too many authentication failures\n\
             Disconnected from 10.0.0.9 port 22\n\
             Connection closed by UNKNOWN port 65535\n",
            "failed",
            Some("ssh: the connection was closed"),
        ),
        (
            255,
            "No ED25519 host key is known for [h]:2222 and you have requested strict checking.\n\
             Host key verification failed.\n",
            "host_key",
            None,
        ),
        (
            255,
            "ssh: connect to host h port 2299: Connection refused\n",
            "unreachable",
            Some("refused"),
        ),
        (
            255,
            "ssh: connect to host h port 22: Connection timed out\n",
            "unreachable",
            Some("timeout"),
        ),
        (
            255,
            "Connection timed out during banner exchange\n",
            "unreachable",
            Some("timeout"),
        ),
        (
            255,
            "ssh: Could not resolve hostname nowhere: Name or service not known\n",
            "unreachable",
            Some("name"),
        ),
        (
            255,
            "ssh: connect to host h port 22: No route to host\n",
            "unreachable",
            None,
        ),
        // A jump host that refuses is not the server that refuses.
        (
            255,
            "me@jump: Permission denied (publickey,password).\n\
             Connection closed by UNKNOWN port 65535\n",
            "failed",
            Some("ssh: the connection was closed"),
        ),
        (
            255,
            "Host key verification failed.\n\
             kex_exchange_identification: Connection closed by remote host\n",
            "failed",
            Some("ssh: the connection was closed"),
        ),
        // A command of the agent that itself could not read a file.
        (
            255,
            "cat: /root/x: Permission denied\n",
            "failed",
            Some("ssh ended with 255"),
        ),
    ];
    for (exit, tail, want, detail) in table {
        let (got, why) = outcome(*exit, tail, &[]);
        assert_eq!((got, why), (*want, *detail), "{tail}");
    }
    // Where `ssh` says who refused, it has to be the server.
    let line = "deploy@10.0.0.1: Permission denied (publickey).\n";
    for (server, want) in [
        ("deploy@10.0.0.1", "refused"),
        ("Deploy@10.0.0.1", "refused"),
        ("deploy@db1.internal", "failed"),
        ("root@10.0.0.1", "failed"),
    ] {
        assert_eq!(outcome(255, line, &[server.into()]).0, want, "{server}");
    }
    for (from, want) in [
        ("10.0.0.1", "refused"),
        // Through a jump host `ssh` has no address of the server to name.
        ("UNKNOWN", "refused"),
        ("10.0.0.9", "failed"),
    ] {
        let tail = format!(
            "Received disconnect from {from} port 22:2: Too many authentication failures\n\
             Disconnected from {from} port 22\n"
        );
        let server = ["deploy@db1".to_string(), "deploy@10.0.0.1".to_string()];
        assert_eq!(outcome(255, &tail, &server).0, want, "{from}");
    }
}

#[test]
fn a_host_key_failure_shows_yards_line_and_not_the_warning_of_ssh() {
    let w = world(vec![server(json!({}))]);
    w.write(
        "behave",
        "echo '@@@@@@@@@@@@@@@@@@@@' >&2\n\
         echo '@ WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED! @' >&2\n\
         echo 'Host key verification failed.' >&2\n\
         sleep 1\nexit 255\n",
    );
    let child = w
        .command(&["connect", "db1", "--", "true"])
        .spawn()
        .unwrap();
    wait_for(|| w.ssh_started());
    // What Core answers after the helper reported another key.
    w.core().servers = vec![server(json!({"state": "needs_you",
        "problem": {"kind": "host_key_changed", "text": "The key changed."}}))];
    let out = finish(child, Duration::from_secs(20));
    assert_eq!(out.status.code(), Some(255));
    assert_eq!(
        stderr(&out),
        "yard connect: db1 needs the user: its key has changed. Wait for the user.\n"
    );
    assert_eq!(w.calls("servers.result")[0]["outcome"], "host_key");
}

#[test]
fn the_login_is_reported_when_it_happens() {
    let w = world(vec![server(json!({}))]);
    w.write("logs-in", "");
    // The result of the login is there while the command still runs.
    w.write("behave", "sleep 30\n");
    let mut child = w
        .command(&["connect", "db1", "--", "true"])
        .spawn()
        .unwrap();
    wait_for(|| w.read("local-code") == "0\n");
    assert_eq!(w.results(), [("ok".to_string(), Value::Null)]);
    assert_eq!(w.calls("servers.result")[0]["revision"], 3);
    assert_eq!(w.read("local-out"), "");
    // SAFETY: a signal to our own child.
    unsafe { libc::kill(child.id() as i32, libc::SIGTERM) };
    child.wait().unwrap();

    // A Core that cannot be asked holds nothing up and nothing is printed.
    w.core().broken = Some((-32004, "no"));
    let out = w.yard(&["servers", "logged-in", "s-1", ATTEMPT]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!((stdout(&out), stderr(&out)), (String::new(), String::new()));
}

#[test]
fn what_a_command_says_after_the_login_blocks_nothing() {
    let w = world(vec![server(json!({}))]);
    w.write("logs-in", "");
    w.write(
        "behave",
        "echo 'u@db1.internal: Permission denied (publickey).' >&2; exit 255\n",
    );
    let out = w.connect();
    assert_eq!(out.status.code(), Some(255));
    assert_eq!(
        stderr(&out),
        "u@db1.internal: Permission denied (publickey).\n\
         yard connect: db1: the command ended with 255, or the connection broke.\n"
    );
}

#[test]
fn a_silent_255_without_a_login_is_not_a_login() {
    let w = world(vec![server(json!({}))]);
    w.write("behave", "exit 255\n");
    let out = w.connect();
    assert_eq!(out.status.code(), Some(255));
    assert_eq!(stderr(&out), "yard connect: db1: the connection failed.\n");
    assert_eq!(w.results()[0].0, "failed");
}

#[test]
fn a_commands_words_about_a_host_key_are_not_swallowed() {
    let w = world(vec![server(json!({}))]);
    w.write("logs-in", "");
    w.write(
        "behave",
        "echo 'Host key verification failed.' >&2; exit 255\n",
    );
    let out = w.connect();
    assert!(
        stderr(&out).starts_with("Host key verification failed.\n"),
        "{}",
        stderr(&out)
    );
}

#[test]
fn another_machines_refusal_is_not_the_servers() {
    let w = world(vec![server(json!({}))]);
    w.write(
        "behave",
        "echo 'u@third: Permission denied (publickey).' >&2; exit 255\n",
    );
    w.connect();
    assert_eq!(w.results()[0].0, "failed");
    // The server under the name the owner's configuration gives it is the server.
    w.requests.lock().unwrap().clear();
    let out = w
        .command(&["connect", "db1", "--", "true"])
        .env("FAKE_SSH_HOSTNAME", "third")
        .output()
        .unwrap();
    assert_eq!(w.results()[0].0, "refused", "{}", stderr(&out));
}

#[test]
fn a_refused_login_says_to_wait() {
    let w = world(vec![server(json!({}))]);
    w.write(
        "behave",
        "echo 'u@db1.internal: Permission denied (password).' >&2; exit 255\n",
    );
    let out = w.connect();
    assert_eq!(out.status.code(), Some(255));
    assert!(
        stderr(&out)
            .contains("yard connect: db1 needs the user: the server refused the login. Wait for"),
        "{}",
        stderr(&out)
    );
    assert_eq!(w.calls("servers.result")[0]["outcome"], "refused");
}

#[test]
fn a_key_file_that_is_missing_or_open_starts_no_ssh() {
    let w = world(vec![server(
        json!({"auth": "key_file", "key_file": "~/id"}),
    )]);
    let out = w.connect();
    assert_eq!(out.status.code(), Some(255));
    assert_eq!(
        stderr(&out),
        "yard connect: db1: There is no file ~/id on this computer.\n"
    );
    w.write("id", "not a real key");
    std::fs::set_permissions(w.path("id"), std::fs::Permissions::from_mode(0o640)).unwrap();
    let out = w.connect();
    assert_eq!(out.status.code(), Some(255));
    assert_eq!(
        stderr(&out),
        "yard connect: db1: Others can read ~/id. Run `chmod 600 ~/id`.\n"
    );
    assert!(!w.ssh_started());
    let details: Vec<Value> = w
        .calls("servers.result")
        .iter()
        .map(|r| r["detail"].clone())
        .collect();
    assert_eq!(details, [json!("missing"), json!("open")]);

    std::fs::set_permissions(w.path("id"), std::fs::Permissions::from_mode(0o600)).unwrap();
    let out = w.connect();
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(w.ssh_started());
}

#[test]
fn an_old_or_missing_ssh_is_said() {
    let old = "yard connect: db1: The `ssh` on this computer is too old: OpenSSH 8.5 or newer is \
               needed.\n";
    for version in ["OpenSSH_8.4p1 Debian", "OpenSSH_7.9", "Dropbear v2022"] {
        let w = world(vec![server(json!({}))]);
        let out = w
            .command(&["connect", "db1", "--", "true"])
            .env("FAKE_SSH_VERSION", version)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(255));
        assert_eq!(stderr(&out), old, "{version}");
        assert!(!w.ssh_started());
        assert_eq!(w.calls("servers.result")[0]["outcome"], "old_program");
    }
    let w = world(vec![server(json!({}))]);
    let out = w
        .command(&["connect", "db1", "--", "true"])
        .env("SWITCHYARD_SSH", w.path("no-such-ssh"))
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(255));
    assert_eq!(
        stderr(&out),
        "yard connect: db1: There is no `ssh` program on this computer.\n"
    );
    assert_eq!(w.calls("servers.result")[0]["outcome"], "no_program");
    let w = world(vec![server(json!({}))]);
    let out = w
        .command(&["connect", "db1", "--", "true"])
        .env("FAKE_SSH_VERSION", "OpenSSH_8.5p1")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
}

#[test]
fn a_server_that_needs_the_owner_is_not_tried() {
    let w = world(vec![server(json!({"state": "needs_you",
        "problem": {"kind": "host_key_new", "text": "Check the server's key."}}))]);
    let out = w.connect();
    assert_eq!(out.status.code(), Some(255));
    assert_eq!(
        stderr(&out),
        "yard connect: db1 needs the user: its key has to be accepted in Switchyard. Wait for \
         the user.\n"
    );
    assert!(!w.ssh_started());
    assert!(w.calls("servers.result").is_empty());

    let out = w.yard(&["connect", "db1", "--check"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(w.read("args").ends_with("db1.internal\0exit\0"));
    assert_eq!(w.calls("servers.result")[0]["outcome"], "ok");
}

#[test]
fn a_check_does_not_try_a_server_that_refused() {
    let waiting = |kind: &str| {
        server(json!({"state": "needs_you", "problem": {"kind": kind, "text": "Why."}}))
    };
    for kind in ["refused", "passphrase", "a_word_of_tomorrow"] {
        let w = world(vec![waiting(kind)]);
        let out = w.yard(&["connect", "db1", "--check"]);
        assert_eq!(out.status.code(), Some(255), "{kind}");
        assert!(!w.ssh_started(), "{kind}");
        assert!(w.results().is_empty(), "{kind}");
    }
    // The owner's try has to get through: nothing was refused, and only a try ends these.
    for kind in [
        "host_key_new",
        "host_key_changed",
        "key_file",
        "no_program",
        "old_program",
    ] {
        let w = world(vec![waiting(kind)]);
        let out = w.yard(&["connect", "db1", "--check"]);
        assert_eq!(out.status.code(), Some(0), "{kind}: {}", stderr(&out));
        assert!(w.ssh_started(), "{kind}");
    }
}

#[test]
fn a_slow_key_store_is_waited_for() {
    let w = world(vec![server(json!({}))]);
    // Longer than Core itself gives its key store.
    w.core().slow_secret = Duration::from_secs(22);
    let out = helper(&w, &["Password:"]);
    assert_eq!(stdout(&out), format!("{PASSWORD}\n"), "{}", stderr(&out));
}

#[test]
fn a_core_that_cannot_be_asked_about_the_key_is_not_a_wrong_key() {
    let w = world(vec![server(json!({}))]);
    w.core().no_key_answer = true;
    // What `ssh` says when it is given no key.
    w.write(
        "behave",
        "echo 'Host key verification failed.' >&2; exit 255\n",
    );
    let out = w.connect();
    assert_eq!(out.status.code(), Some(255));
    assert_eq!(
        stderr(&out),
        "yard connect: db1: Switchyard could not be asked about the server's key, so nothing \
         was sent. Try again.\n"
    );
    assert_eq!(
        w.results(),
        [(
            "failed".to_string(),
            json!("yard: Switchyard could not be asked about the key")
        )]
    );
}

#[test]
fn a_removed_or_changed_server_ends_the_connection() {
    let start = || {
        let w = world(vec![server(json!({}))]);
        w.write("behave", "exec sleep 60\n");
        let child = w
            .command(&["connect", "db1", "--", "true"])
            .spawn()
            .unwrap();
        wait_for(|| w.ssh_started());
        (w, child)
    };
    let (removed, first) = start();
    let (changed, second) = start();
    let (silent, mut third) = start();
    removed.core().servers.clear();
    changed.core().servers[0]["revision"] = json!(4);
    {
        let mut core = silent.core();
        core.servers.clear();
        core.silent = true;
    }
    let began = Instant::now();
    for child in [first, second] {
        let out = finish(child, Duration::from_secs(20));
        assert_eq!(out.status.code(), Some(255));
        assert!(
            stderr(&out).starts_with("yard connect: db1 was removed or changed"),
            "{}",
            stderr(&out)
        );
    }
    assert_eq!(
        changed.results(),
        [(
            "failed".to_string(),
            json!("yard: the server was removed or changed")
        )]
    );
    // A Core that does not answer ends nothing.
    std::thread::sleep(Duration::from_secs(17).saturating_sub(began.elapsed()));
    assert!(third.try_wait().unwrap().is_none());
    assert!(silent.calls("servers.list").len() >= 2);
    // A signal to `yard` is passed on to ssh.
    // SAFETY: a signal to our own child.
    unsafe { libc::kill(third.id() as i32, libc::SIGTERM) };
    let out = finish(third, Duration::from_secs(10));
    assert_eq!(out.status.code(), Some(255));
    wait_for(|| gone(&silent.read("pid")));
    assert_eq!(
        silent.results(),
        [("failed".to_string(), json!("yard: told to end"))]
    );
}

fn gone(pid: &str) -> bool {
    let pid: i32 = pid.trim().parse().unwrap();
    // SAFETY: signal 0 only asks whether the process is there.
    unsafe { libc::kill(pid, 0) != 0 }
}

#[test]
fn a_killed_yard_leaves_nothing_of_ssh() {
    let w = world(vec![server(json!({}))]);
    // As the `ssh` of a jump host: a second process in the group.
    w.write("behave", "sleep 60 &\necho $! >\"$dir/jump\"\nwait\n");
    let mut child = w
        .command(&["connect", "db1", "--", "true"])
        .spawn()
        .unwrap();
    wait_for(|| w.read("jump").ends_with('\n'));
    // SIGKILL: `yard` can do nothing about it itself.
    child.kill().unwrap();
    child.wait().unwrap();
    wait_for(|| gone(&w.read("pid")) && gone(&w.read("jump")));
}

#[test]
fn the_time_limit_ends_ssh() {
    let w = world(vec![server(json!({}))]);
    w.write("behave", "sleep 60\n");
    let began = Instant::now();
    let child = w
        .command(&["connect", "db1", "--timeout", "1", "--", "true"])
        .spawn()
        .unwrap();
    let out = finish(child, Duration::from_secs(20));
    assert!(began.elapsed() < Duration::from_secs(10));
    assert_eq!(out.status.code(), Some(255));
    assert!(
        stderr(&out).starts_with(
            "yard connect: db1: stopped after 1 seconds. The command may still run on the server."
        ),
        "{}",
        stderr(&out)
    );
    let help = w.yard(&["connect", "--help"]);
    let help = String::from_utf8_lossy(&help.stdout)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    assert!(help.contains("may still run on the server"), "{help}");
    assert!(help.contains("timeout 60 COMMAND"), "{help}");
    let stopped = json!("yard: stopped at the time limit");
    assert_eq!(w.results(), [("failed".to_string(), stopped)]);

    w.write("behave", "sleep 2\nexit 5\n");
    let out = w.yard(&["connect", "db1", "--timeout", "0", "--", "true"]);
    assert_eq!(out.status.code(), Some(5), "{}", stderr(&out));

    let out = w.yard(&["connect", "db1", "--timeout", "86401", "--", "true"]);
    assert_eq!(out.status.code(), Some(255));
    assert!(stderr(&out).starts_with("yard connect:"));

    assert_eq!(time_limit(None, false), Some(Duration::from_secs(600)));
    assert_eq!(time_limit(None, true), None);
    assert_eq!(time_limit(Some(0), false), None);
    assert_eq!(time_limit(Some(7), true), Some(Duration::from_secs(7)));
}

#[test]
fn input_and_output_are_untouched() {
    let w = world(vec![server(json!({}))]);
    w.write("behave", "cat\n");
    let mut random = vec![0u8; 1 << 20];
    std::fs::File::open("/dev/urandom")
        .unwrap()
        .read_exact(&mut random)
        .unwrap();
    let mut child = w
        .command(&["connect", "db1", "--", "cat"])
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let mut pipe = child.stdin.take().unwrap();
    let data = random.clone();
    let writer = std::thread::spawn(move || pipe.write_all(&data).unwrap());
    let out = child.wait_with_output().unwrap();
    writer.join().unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert!(out.stdout == random, "{} bytes", out.stdout.len());
}

// ---------------------------------------------------------------- names and versions

#[test]
fn an_unknown_name_lists_the_names() {
    let w = world(vec![
        server(json!({})),
        server(json!({"id": "s-2", "name": "Build"})),
    ]);
    let out = w.yard(&["connect", "web", "--", "true"]);
    assert_eq!(out.status.code(), Some(255));
    assert_eq!(
        stderr(&out),
        "yard connect: there is no server named web. The servers of this agent: db1, Build.\n"
    );
    let out = w.yard(&["connect", "BUILD", "--", "true"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(w.calls("servers.host_key")[0]["id"], "s-2");

    w.core().servers.clear();
    let out = w.yard(&["connect", "db1"]);
    assert!(stderr(&out).contains("This agent has no servers"));
}

#[test]
fn an_older_runner_is_said() {
    let w = world(vec![]);
    w.core().broken = Some((-32601, "method not found"));
    let out = w.yard(&["connect", "db1"]);
    assert_eq!(out.status.code(), Some(255));
    assert_eq!(
        stderr(&out),
        "yard connect: Update Switchyard on this computer to use servers.\n"
    );
    let out = w.yard(&["servers"]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(
        stderr(&out),
        "yard: Update Switchyard on this computer to use servers.\n"
    );
}

#[test]
fn the_list_shows_name_protocol_address_and_state() {
    let w = world(vec![
        server(json!({"user": "deploy"})),
        server(
            json!({"id": "s-2", "name": "build", "address": "10.0.4.17", "port": 2222,
            "state": "needs_you",
            "problem": {"kind": "host_key_new", "text": "Check the server's key."}}),
        ),
        server(json!({"id": "s-3", "name": "v6", "address": "::1", "port": 22, "state": "new"})),
    ]);
    let out = w.yard(&["servers"]);
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    let text = stdout(&out);
    for want in [
        "db1",
        "deploy@db1.internal",
        "Ready",
        "10.0.4.17, port 2222",
        "Check the server's key.",
        "::1, port 22",
        "Not tried",
    ] {
        assert!(text.contains(want), "{want}: {text}");
    }
    assert_eq!(w.calls("servers.list"), [json!({"session_id": "agent-1"})]);
    let out = w.yard(&["servers", "--json", "--session", "other"]);
    let json: Value = serde_json::from_str(&stdout(&out)).unwrap();
    assert_eq!(json["servers"][0]["name"], "db1");
    assert_eq!(w.calls("servers.list")[1], json!({"session_id": "other"}));
}

#[test]
fn the_session_and_socket_given_reach_the_helpers() {
    let w = world(vec![server(json!({}))]);
    let socket = w.socket.to_str().unwrap().to_string();
    let out = w
        .command(&[
            "--socket",
            &socket,
            "connect",
            "db1",
            "--session",
            "agent-9",
        ])
        .env_remove("SWITCHYARD_SOCKET")
        .env_remove("SWITCHYARD_SESSION_ID")
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
    assert_eq!(w.calls("servers.host_key")[0]["session_id"], "agent-9");
}

#[test]
fn an_rdp_server_takes_no_command() {
    let w = world(vec![server(json!({"protocol": "rdp"}))]);
    let out = w.yard(&["connect", "db1", "--", "dir"]);
    assert_eq!(out.status.code(), Some(255));
    assert!(stderr(&out).starts_with("yard connect:"));
    assert!(!w.ssh_started());
}
