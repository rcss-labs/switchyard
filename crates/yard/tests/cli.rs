//! Runs the real `yard` binary against a fake Core on a temp socket.

use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixListener;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// How the fake Core answers one request.
enum Reply {
    Result(Value),
    Error(i64, &'static str),
}

struct FakeCore {
    _dir: tempfile::TempDir,
    socket: PathBuf,
    requests: Arc<Mutex<Vec<Value>>>,
}

fn fake_core(handler: impl Fn(&Value) -> Reply + Send + Sync + 'static) -> FakeCore {
    let dir = tempfile::Builder::new()
        .prefix("yd")
        .tempdir_in("/tmp")
        .unwrap();
    let socket = dir.path().join("c.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    let requests = Arc::new(Mutex::new(Vec::new()));
    let log = requests.clone();
    let handler = Arc::new(handler);
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else { break };
            let (log, handler) = (log.clone(), handler.clone());
            std::thread::spawn(move || {
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut writer = stream;
                let mut line = String::new();
                while reader.read_line(&mut line).unwrap_or(0) > 0 {
                    let req: Value = serde_json::from_str(&line).unwrap();
                    line.clear();
                    log.lock().unwrap().push(req.clone());
                    let out = match handler(&req) {
                        Reply::Result(r) => json!({"jsonrpc": "2.0", "id": req["id"], "result": r}).to_string(),
                        Reply::Error(c, m) => json!({"jsonrpc": "2.0", "id": req["id"], "error": {"code": c, "message": m}}).to_string(),
                    };
                    let _ = writeln!(writer, "{out}");
                }
            });
        }
    });
    FakeCore {
        _dir: dir,
        socket,
        requests,
    }
}

fn yard(socket: &PathBuf, args: &[&str], stdin: &str, env: &[(&str, &str)]) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_yard"));
    cmd.args(args)
        .env("SWITCHYARD_SOCKET", socket)
        .env_remove("SWITCHYARD_SESSION_ID")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (k, v) in env {
        cmd.env(k, v);
    }
    let mut child = cmd.spawn().unwrap();
    let mut pipe = child.stdin.take().unwrap();
    let data = stdin.as_bytes().to_vec();
    std::thread::spawn(move || {
        let _ = pipe.write_all(&data);
    });
    child.wait_with_output().unwrap()
}

fn stdout_json(out: &Output) -> Value {
    serde_json::from_slice(&out.stdout).unwrap_or_else(|e| {
        panic!(
            "stdout is not JSON ({e}): {:?}",
            String::from_utf8_lossy(&out.stdout)
        )
    })
}

#[test]
fn hook_event_never_fails_the_agent() {
    let out = yard(
        &PathBuf::from("/tmp/sy-no-such-socket"),
        &["hook", "event", "Stop", "--session", "s"],
        "{}",
        &[],
    );
    assert_eq!(out.status.code(), Some(0));
    assert!(out.stdout.is_empty());

    let core = fake_core(|_| Reply::Result(json!({})));
    let out = yard(
        &core.socket,
        &["hook", "event", "--session", "s"],
        r#"{"hook_event_name":"PostToolUse","x":1}"#,
        &[],
    );
    assert_eq!(out.status.code(), Some(0));
    assert!(out.stdout.is_empty());
    let req = core.requests.lock().unwrap()[0].clone();
    assert_eq!(req["method"], "hook.event");
    assert_eq!(req["params"]["event"], "PostToolUse");
    assert_eq!(req["params"]["payload"]["x"], 1);
}

/// Codex ends the hooks of these two events after 3 s. Core has the event by then, and works on it
/// whether or not the hook still waits.
#[test]
fn the_report_of_an_ending_agent_is_over_before_codex_cuts_it_off() {
    for event in ["SessionEnd", "Interrupt"] {
        let core = fake_core(|_| {
            std::thread::sleep(Duration::from_secs(6));
            Reply::Result(json!({}))
        });
        let started = std::time::Instant::now();
        let out = yard(
            &core.socket,
            &["hook", "event", "--agent", "codex", "--session", "s"],
            &json!({"hook_event_name": event}).to_string(),
            &[],
        );
        let took = started.elapsed();
        assert!(took < Duration::from_millis(2900), "{event}: {took:?}");
        assert_eq!(out.status.code(), Some(0));
        assert_eq!(core.requests.lock().unwrap()[0]["params"]["event"], event);
    }
}

/// Without a click nothing is printed: an older Runner or Core, a question that is over, an error.
#[test]
fn a_waiting_hook_prints_nothing_unless_it_is_given_an_answer() {
    let payload = r#"{"hook_event_name":"PermissionRequest","tool_name":"Bash"}"#;
    let claude = ["hook", "event", "--agent", "claude", "--session", "s"];
    type Answer = fn() -> Reply;
    let cases: [(&str, Answer, usize); 3] = [
        ("older Runner", || Reply::Error(-32601, "unknown method"), 2),
        ("over", || Reply::Result(json!({"gone": true})), 2),
        ("unknown session", || Reply::Error(-32001, "not found"), 2),
    ];
    for (case, answer, calls) in cases {
        let core = fake_core(move |req| match req["method"].as_str() {
            Some("hook.event") => Reply::Result(json!({"question_id": "q1"})),
            _ => answer(),
        });
        let out = yard(&core.socket, &claude, payload, &[]);
        assert_eq!(out.status.code(), Some(0), "{case}");
        assert!(out.stdout.is_empty(), "{case}: {out:?}");
        let requests = core.requests.lock().unwrap();
        assert_eq!(requests.len(), calls, "{case}: {requests:?}");
        assert_eq!(requests[1]["method"], "hook.answer");
        assert_eq!(
            requests[1]["params"],
            json!({"session_id": "s", "question_id": "q1"})
        );
    }
    // It asks again while there is nothing to say yet.
    let asked = std::sync::atomic::AtomicUsize::new(0);
    let core = fake_core(move |req| match req["method"].as_str() {
        Some("hook.event") => Reply::Result(json!({"question_id": "q1"})),
        _ if asked.fetch_add(1, std::sync::atomic::Ordering::SeqCst) < 2 => {
            Reply::Result(json!({}))
        }
        _ => Reply::Result(json!({"output": {"a": 1}})),
    });
    let out = yard(&core.socket, &claude, payload, &[]);
    assert_eq!(stdout_json(&out), json!({"a": 1}));
    assert_eq!(core.requests.lock().unwrap().len(), 4);
    // Codex shows no dialog while its hook runs: it must not wait, whatever Core says.
    let core = fake_core(|_| Reply::Result(json!({"question_id": "q1"})));
    let codex = ["hook", "event", "--agent", "codex", "--session", "s"];
    let out = yard(&core.socket, &codex, payload, &[]);
    assert!(out.stdout.is_empty());
    assert_eq!(core.requests.lock().unwrap().len(), 1);
}

fn aws_reply() -> Reply {
    Reply::Result(json!({
        "Version": 1, "AccessKeyId": "AKIAEXAMPLE", "SecretAccessKey": "s3cr3t-value",
        "SessionToken": "tok", "Expiration": "2030-01-01T00:00:00Z", "Internal": "must not leak"
    }))
}

#[test]
fn creds_aws_prints_only_the_credential_process_json() {
    let core = fake_core(|_| aws_reply());
    let out = yard(
        &core.socket,
        &["creds", "aws", "--binding", "agent-ro"],
        "",
        &[("SWITCHYARD_SESSION_ID", "sy-9")],
    );
    assert_eq!(out.status.code(), Some(0));
    let v = stdout_json(&out);
    assert_eq!(v["Version"], 1);
    assert_eq!(v["AccessKeyId"], "AKIAEXAMPLE");
    assert!(v.get("Internal").is_none());
    assert_eq!(String::from_utf8_lossy(&out.stdout).lines().count(), 1);
    assert!(out.stderr.is_empty());
    let req = core.requests.lock().unwrap()[0].clone();
    assert_eq!(req["method"], "creds.aws");
    assert_eq!(
        req["params"],
        json!({"session_id": "sy-9", "binding": "agent-ro"})
    );
}

#[test]
fn creds_aws_failures_leave_stdout_empty_and_stderr_free_of_secrets() {
    let core = fake_core(|_| Reply::Error(-32004, "credentials unavailable"));
    let out = yard(
        &core.socket,
        &["creds", "aws", "--session", "s", "--binding", "b"],
        "",
        &[],
    );
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
    assert!(String::from_utf8_lossy(&out.stderr).contains("credentials unavailable"));

    // Malformed credentials are refused and not echoed.
    let core = fake_core(|_| {
        Reply::Result(json!({"Version": 2, "AccessKeyId": "A", "SecretAccessKey": "topsecret"}))
    });
    let out = yard(
        &core.socket,
        &["creds", "aws", "--session", "s", "--binding", "b"],
        "",
        &[],
    );
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
    assert!(!String::from_utf8_lossy(&out.stderr).contains("topsecret"));

    let out = yard(
        &PathBuf::from("/tmp/sy-no-such-socket"),
        &["creds", "aws", "--session", "s", "--binding", "b"],
        "",
        &[],
    );
    assert_eq!(out.status.code(), Some(3));
    assert!(out.stdout.is_empty());

    let out = yard(&core.socket, &["creds", "aws", "--binding", "b"], "", &[]);
    assert_eq!(out.status.code(), Some(1), "needs a session");
    assert!(out.stdout.is_empty());
}

#[test]
fn creds_git_relays_input_and_prints_core_output() {
    let core = fake_core(|_| Reply::Result(json!({"output": "username=x\npassword=y\n"})));
    let out = yard(
        &core.socket,
        &["creds", "git", "get", "--session", "s"],
        "protocol=https\nhost=github.com\n\n",
        &[],
    );
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "username=x\npassword=y\n"
    );
    let req = core.requests.lock().unwrap()[0].clone();
    assert_eq!(req["params"]["operation"], "get");
    assert_eq!(
        req["params"]["input"],
        "protocol=https\nhost=github.com\n\n"
    );
}

fn session_json() -> Value {
    json!({
        "id": "sy-1", "name": "fix thing", "agent": "claude", "host": "local", "workspace_kind": "scratch",
        "path": "/p", "tmux_target": "t", "state": "running",
        "created_at": "2026-01-01T00:00:00Z"
    })
}

#[test]
fn list_prints_a_table_and_json() {
    let core = fake_core(|_| Reply::Result(json!([session_json()])));
    let out = yard(&core.socket, &["list"], "", &[]);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        text.contains("sy-1") && text.contains("running") && text.contains("fix thing"),
        "{text}"
    );
    let out = yard(&core.socket, &["list", "--json"], "", &[]);
    assert_eq!(stdout_json(&out)[0]["id"], "sy-1");
}

#[test]
fn a_response_of_several_mebibytes_is_read() {
    // Core's owner socket answers lines up to 8 MiB (a 1 MiB file with escapes); yard reads more.
    let mut session = session_json();
    session["name"] = json!("n".repeat(7 << 20));
    let core = fake_core(move |_| Reply::Result(json!([session.clone()])));
    let out = yard(&core.socket, &["list", "--json"], "", &[]);
    assert_eq!(stdout_json(&out)[0]["id"], "sy-1");
}

#[test]
fn new_can_turn_remote_control_on_or_off_and_otherwise_leaves_it_to_the_setting() {
    let core = fake_core(|_| Reply::Result(session_json()));
    for (flag, want) in [
        (Some("--remote-control"), json!(true)),
        (Some("--no-remote-control"), json!(false)),
        (None, json!(null)),
    ] {
        let args: Vec<&str> = ["new"].into_iter().chain(flag).collect();
        let out = yard(&core.socket, &args, "", &[]);
        assert_eq!(out.status.code(), Some(0));
        let sent = core.requests.lock().unwrap().last().unwrap()["params"].clone();
        assert_eq!(sent.get("remote_control").unwrap_or(&json!(null)), &want);
    }
    let both = yard(
        &core.socket,
        &["new", "--remote-control", "--no-remote-control"],
        "",
        &[],
    );
    assert_eq!(both.status.code(), Some(2));
}

#[test]
fn new_builds_the_create_request() {
    let core = fake_core(|_| Reply::Result(session_json()));
    let out = yard(
        &core.socket,
        &[
            "new", "--name", "n", "--repo", "/r", "--branch", "b", "--agent", "codex", "--host",
            "box", "--prompt", "hi",
        ],
        "",
        &[],
    );
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let p = core.requests.lock().unwrap()[0]["params"].clone();
    assert_eq!(
        p["workspace"],
        json!({"kind": "worktree", "repo_path": "/r", "branch": "b", "base_branch": null})
    );
    assert_eq!(p["agent"], "codex");
    assert_eq!(p["host"], "box");
    assert_eq!(p["first_prompt"], "hi");

    yard(&core.socket, &["new"], "", &[]);
    assert_eq!(
        core.requests.lock().unwrap()[1]["params"]["workspace"],
        json!({"kind": "scratch"})
    );
    let out = yard(
        &core.socket,
        &["new", "--repo", "/r", "--folder", "/f"],
        "",
        &[],
    );
    assert_eq!(
        out.status.code(),
        Some(2),
        "conflicting workspaces are a usage error"
    );
}

const AS_AGENT: &[(&str, &str)] = &[("SWITCHYARD_SESSION_ID", "sy-9")];

/// The methods a fake Core was asked for, with their params.
fn asked(core: &FakeCore) -> Vec<(String, Value)> {
    let requests = core.requests.lock().unwrap();
    let one = |r: &Value| (r["method"].as_str().unwrap().into(), r["params"].clone());
    requests.iter().map(one).collect()
}

#[test]
fn new_and_list_name_their_opener_inside_an_agent() {
    let core = fake_core(|req| match req["method"].as_str() {
        Some("agents.open" | "sessions.create") => Reply::Result(session_json()),
        _ => Reply::Result(json!([session_json()])),
    });
    assert!(yard(&core.socket, &["new", "--name", "n"], "", AS_AGENT)
        .status
        .success());
    assert!(yard(&core.socket, &["list"], "", AS_AGENT).status.success());
    assert!(yard(&core.socket, &["new"], "", &[]).status.success());
    assert!(yard(&core.socket, &["list"], "", &[]).status.success());
    let asked = asked(&core);
    let methods: Vec<&str> = asked.iter().map(|(m, _)| m.as_str()).collect();
    assert_eq!(
        methods,
        [
            "agents.open",
            "agents.list",
            "sessions.create",
            "sessions.list"
        ]
    );
    assert_eq!(asked[0].1["opener"], "sy-9");
    assert_eq!(asked[0].1["name"], "n");
    assert_eq!(asked[0].1["workspace"], json!({"kind": "scratch"}));
    assert_eq!(asked[0].1["host"], json!(null));
    assert_eq!(asked[1].1, json!({"opener": "sy-9"}));
    assert!(asked[2].1.get("opener").is_none());
}

#[test]
fn new_falls_back_when_core_does_not_know_agents_open() {
    let core = fake_core(|req| match req["method"].as_str() {
        Some("agents.open" | "agents.list") => Reply::Error(-32601, "unknown method"),
        Some("sessions.create") => Reply::Result(session_json()),
        _ => Reply::Result(json!([session_json()])),
    });
    for args in [["new"], ["list"]] {
        let out = yard(&core.socket, &args, "", AS_AGENT);
        assert!(out.status.success(), "{args:?}: {out:?}");
        assert!(String::from_utf8_lossy(&out.stdout).contains("sy-1"));
    }
    let asked = asked(&core);
    let methods: Vec<&str> = asked.iter().map(|(m, _)| m.as_str()).collect();
    assert_eq!(
        methods,
        [
            "agents.open",
            "sessions.create",
            "agents.list",
            "sessions.list"
        ]
    );
    assert!(asked[1].1.get("opener").is_none());

    // Any other refusal stands.
    let core = fake_core(|_| Reply::Error(-32602, "unknown host"));
    let out = yard(&core.socket, &["new"], "", AS_AGENT);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(core.requests.lock().unwrap().len(), 1);
}

#[test]
fn an_agent_is_told_to_update_when_neither_method_is_known() {
    let core = fake_core(|_| Reply::Error(-32601, "unknown method sessions.create"));
    for args in [["new"], ["list"]] {
        let out = yard(&core.socket, &args, "", AS_AGENT);
        assert_eq!(out.status.code(), Some(1), "{args:?}");
        let said = String::from_utf8_lossy(&out.stderr);
        assert!(
            said.contains("Switchyard or its Runner on this host needs an update"),
            "{said}"
        );
        assert!(!said.contains("unknown method"), "{said}");
    }
}

/// A terminal left from a removed session keeps its id. Core's own socket takes the plain
/// calls all the same.
#[test]
fn an_unknown_opener_falls_back_on_cores_own_socket() {
    for args in [["new"], ["list"]] {
        let core = fake_core(|req| match req["method"].as_str() {
            Some("agents.open" | "agents.list") => Reply::Error(-32001, "session not found"),
            Some("sessions.create") => Reply::Result(session_json()),
            _ => Reply::Result(json!([session_json()])),
        });
        let out = yard(&core.socket, &args, "", AS_AGENT);
        assert!(out.status.success(), "{args:?}: {out:?}");
        assert!(String::from_utf8_lossy(&out.stdout).contains("sy-1"));
        let asked = asked(&core);
        assert_eq!(asked.len(), 2, "{asked:?}");
        assert!(asked[1].0.starts_with("sessions."), "{asked:?}");
        assert!(asked[1].1.get("opener").is_none());
    }
}

/// A host's link relays no `sessions.*`.
#[test]
fn an_unknown_opener_is_named_by_its_variable_over_a_hosts_link() {
    let core = fake_core(|req| match req["method"].as_str() {
        Some("agents.open" | "agents.list") => Reply::Error(-32001, "session not found"),
        _ => Reply::Error(-32601, "unknown method"),
    });
    for args in [["new"], ["list"]] {
        let out = yard(&core.socket, &args, "", AS_AGENT);
        assert_eq!(out.status.code(), Some(1), "{args:?}");
        let said = String::from_utf8_lossy(&out.stderr);
        let meant = "SWITCHYARD_SESSION_ID points to a session this Switchyard does not have";
        assert!(said.contains(meant), "{said}");
    }
    // Something else that is not there keeps its own words.
    let core = fake_core(|_| Reply::Error(-32001, "inbox item not found"));
    let out = yard(&core.socket, &["new", "--source-item", "i"], "", AS_AGENT);
    assert!(String::from_utf8_lossy(&out.stderr).contains("inbox item not found"));
    assert_eq!(core.requests.lock().unwrap().len(), 1);
}

#[test]
fn json_output_is_the_whole_session() {
    let core = fake_core(|_| Reply::Result(session_json()));
    let args = ["new", "--source-item", "item-1", "--json"];
    let out = yard(&core.socket, &args, "", AS_AGENT);
    assert_eq!(stdout_json(&out), session_json());
    let asked = asked(&core);
    assert_eq!(asked[0].0, "agents.open");
    assert_eq!(asked[0].1["source_item_id"], "item-1");
}

const OPENCODE_DOES_NOT_ASK: &str = "OpenCode runs commands and edits files without asking, unless your OpenCode configuration says otherwise.";

fn session_of_agent(agent: &str) -> Value {
    let mut session = session_json();
    session["agent"] = json!(agent);
    session
}

#[test]
fn new_says_that_opencode_does_not_ask() {
    let core = fake_core(|_| Reply::Result(session_of_agent("opencode")));
    let out = yard(&core.socket, &["new", "--name", "fix thing"], "", &[]);
    assert!(out.status.success(), "{out:?}");
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(
        err.matches(OPENCODE_DOES_NOT_ASK).count(),
        1,
        "stderr: {err}"
    );
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "sy-1  running  fix thing\n"
    );

    let out = yard(
        &core.socket,
        &["new", "--name", "fix thing", "--json"],
        "",
        &[],
    );
    assert!(out.status.success(), "{out:?}");
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(
        err.matches(OPENCODE_DOES_NOT_ASK).count(),
        1,
        "stderr: {err}"
    );
    assert_eq!(stdout_json(&out), session_of_agent("opencode"));
}

#[test]
fn new_says_nothing_of_the_other_kinds() {
    let core = fake_core(|_| Reply::Result(session_json()));
    let out = yard(&core.socket, &["new", "--name", "fix thing"], "", &[]);
    assert!(out.status.success(), "{out:?}");
    assert!(
        out.stderr.is_empty(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn host_add_registers_the_host() {
    let core = fake_core(|_| {
        Reply::Result(json!({"name": "box", "ssh_target": "u@box", "status": "connecting"}))
    });
    let out = yard(
        &core.socket,
        &["host", "add", "box", "u@box", "--no-install"],
        "",
        &[],
    );
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let reqs = core.requests.lock().unwrap().clone();
    assert_eq!(reqs[0]["method"], "hosts.list");
    assert_eq!(reqs[1]["method"], "hosts.add");
    assert_eq!(
        reqs[1]["params"],
        json!({"name": "box", "ssh_target": "u@box"})
    );
}

#[test]
fn host_list_prints_hosts() {
    let core = fake_core(|_| {
        Reply::Result(json!([{"name": "box", "ssh_target": "u@box", "status": "connected"}]))
    });
    let out = yard(&core.socket, &["host", "list"], "", &[]);
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("box") && text.contains("connected") && text.contains("u@box"));
}

#[test]
fn every_command_has_help_text() {
    let nowhere = PathBuf::from("/tmp/sy-none");
    let commands: &[&[&str]] = &[
        &[],
        &["attach"],
        &["new"],
        &["list"],
        &["host"],
        &["host", "add"],
        &["host", "list"],
        &["host", "remove"],
        &["hook"],
        &["hook", "event"],
        &["creds"],
        &["creds", "aws"],
        &["creds", "git"],
    ];
    for cmd in commands {
        let mut args: Vec<&str> = cmd.to_vec();
        args.push("--help");
        let out = yard(&nowhere, &args, "", &[]);
        assert_eq!(out.status.code(), Some(0), "{args:?}");
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(
            text.contains("Usage:") && text.len() > 80,
            "{args:?}: {text}"
        );
    }
}

// ---- connector set and host add ----

#[test]
fn connector_set_reads_the_token_from_stdin_and_never_from_argv() {
    let core = fake_core(|req| match req["method"].as_str().unwrap() {
        "connectors.set_token" => Reply::Result(json!({})),
        _ => Reply::Error(-32603, "unexpected"),
    });
    let out = yard(
        &core.socket,
        &["connector", "set", "github"],
        "ghp_secretvalue\n",
        &[],
    );
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let requests = core.requests.lock().unwrap();
    assert_eq!(requests[0]["method"], "connectors.set_token");
    assert_eq!(
        requests[0]["params"],
        json!({"name": "github", "token": "ghp_secretvalue"})
    );
    assert!(!String::from_utf8_lossy(&out.stdout).contains("ghp_secretvalue"));
    assert!(!String::from_utf8_lossy(&out.stderr).contains("ghp_secretvalue"));
}

#[test]
fn connector_set_refuses_an_empty_token_before_calling_core() {
    let core = fake_core(|_| Reply::Result(json!({})));
    let out = yard(&core.socket, &["connector", "set", "github"], "\n", &[]);
    assert!(!out.status.success());
    assert!(core.requests.lock().unwrap().is_empty());
}

#[test]
fn connector_list_keeps_the_longest_name_apart_from_its_state() {
    let core = fake_core(|_| {
        Reply::Result(json!([
            {"name": "jira", "is_set": true},
            {"name": "yumdrake_agents", "is_set": false},
        ]))
    });
    let out = yard(&core.socket, &["connector", "list"], "", &[]);
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "jira             set\nyumdrake_agents  not set\n"
    );
}

struct FakeSsh {
    dir: tempfile::TempDir,
}

/// `ssh` and `scp` stand-ins that log their argv (and stdin) and answer `uname`.
fn fake_ssh(machine: &str) -> FakeSsh {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::Builder::new()
        .prefix("fs")
        .tempdir_in("/tmp")
        .unwrap();
    let log = dir.path().join("calls.log");
    let write = |name: &str, body: String| {
        let p = dir.path().join(name);
        std::fs::write(&p, body).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    };
    write(
        "ssh",
        format!(
            "#!/bin/sh\nprintf 'ssh' >> '{log}'\nfor a in \"$@\"; do printf ' [%s]' \"$a\" >> '{log}'; done\nprintf '\\n' >> '{log}'\n\
             if [ -f '{fail}' ] && case \"$*\" in *\"$(cat '{fail}')\"*) true;; *) false;; esac; then echo 'boom' >&2; exit 1; fi\n\
             case \"$*\" in *'uname -sm'*) echo 'Linux {machine}';; *'cat .local/share/switchyard/runner-link.hash'*) cat '{log}.oldhash' 2>/dev/null || true;; *'echo yes'*) if test -f '{log}.hadrunner'; then echo yes; fi;; *'cat > '*) cat >> '{log}.stdin';; esac\n",
            log = log.display(),
            fail = dir.path().join("fail-on").display()
        ),
    );
    write(
        "scp",
        format!(
            "#!/bin/sh\nprintf 'scp' >> '{log}'\nfor a in \"$@\"; do printf ' [%s]' \"$a\" >> '{log}'; done\nprintf '\\n' >> '{log}'\n",
            log = log.display()
        ),
    );
    std::fs::create_dir(dir.path().join("runners")).unwrap();
    for f in [
        "switchyard-runner-linux-amd64",
        "switchyard-runner-linux-arm64",
    ] {
        if machine == "x86_64" && f.ends_with("arm64") {
            continue;
        }
        std::fs::write(dir.path().join("runners").join(f), "binary").unwrap();
    }
    FakeSsh { dir }
}

impl FakeSsh {
    fn env(&self) -> Vec<(String, String)> {
        let p = |n: &str| self.dir.path().join(n).display().to_string();
        vec![
            ("SWITCHYARD_SSH".into(), p("ssh")),
            ("SWITCHYARD_SCP".into(), p("scp")),
            ("SWITCHYARD_RUNNER_DIR".into(), p("runners")),
        ]
    }
    fn log(&self) -> String {
        std::fs::read_to_string(self.dir.path().join("calls.log")).unwrap_or_default()
    }
    /// Every ssh command that contains this text fails.
    fn fail_on(&self, text: &str) {
        std::fs::write(self.dir.path().join("fail-on"), text).unwrap();
    }
    /// The host has a Runner and a link key from an earlier installation.
    fn has_runner(&self, hash: &str) {
        std::fs::write(self.dir.path().join("calls.log.hadrunner"), "").unwrap();
        std::fs::write(self.dir.path().join("calls.log.oldhash"), hash).unwrap();
    }
}

fn host_add(core: &FakeCore, fake: &FakeSsh, args: &[&str]) -> Output {
    let env = fake.env();
    let env: Vec<(&str, &str)> = env.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    yard(&core.socket, args, "", &env)
}

fn host_core() -> FakeCore {
    fake_core(|req| match req["method"].as_str().unwrap() {
        "hosts.list" => Reply::Result(json!([])),
        "hosts.add" => {
            Reply::Result(json!({"name": "dev", "ssh_target": "me@dev", "status": "connecting"}))
        }
        _ => Reply::Error(-32603, "unexpected"),
    })
}

/// A Core that knows `dev` at `target`.
fn host_core_knowing(target: &'static str, add: Reply) -> FakeCore {
    let add = std::sync::Mutex::new(Some(add));
    fake_core(move |req| match req["method"].as_str().unwrap() {
        "hosts.list" => {
            Reply::Result(json!([{"name": "dev", "ssh_target": target, "status": "needs_update"}]))
        }
        "hosts.add" => add.lock().unwrap().take().unwrap(),
        _ => Reply::Error(-32603, "unexpected"),
    })
}

#[test]
fn host_add_installs_the_runner_with_strict_ssh_then_registers_the_host() {
    let fake = fake_ssh("x86_64");
    let core = host_core();
    let out = host_add(&core, &fake, &["host", "add", "dev", "me@dev"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let log = fake.log();
    let lines: Vec<&str> = log.lines().collect();
    assert!(lines.len() >= 6, "{log}");
    for line in &lines {
        assert!(
            line.contains("[BatchMode=yes]") && line.contains("[StrictHostKeyChecking=yes]"),
            "{line}"
        );
        assert!(!line.contains("StrictHostKeyChecking=no"));
        let dashes = line.find("[--]").expect("-- before the target");
        assert!(line.find("[me@dev").unwrap() > dashes);
    }
    let scp = lines.iter().find(|l| l.starts_with("scp")).unwrap();
    assert!(
        scp.contains("switchyard-runner-linux-amd64")
            && scp.contains("[me@dev:.local/bin/switchyard-runner.new]"),
        "{scp}"
    );
    assert!(log.contains("ln -sf switchyard-runner .local/bin/yard"));
    assert!(log.contains("systemctl --user"));
    let unit = std::fs::read_to_string(fake.dir.path().join("calls.log.stdin")).unwrap();
    assert!(unit.contains("ExecStart=%h/.local/bin/switchyard-runner serve"));
    let methods: Vec<String> = core
        .requests
        .lock()
        .unwrap()
        .iter()
        .map(|r| r["method"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(
        methods,
        ["hosts.list", "hosts.add"],
        "registers only after the install"
    );
}

#[test]
fn host_add_picks_the_arm64_runner_for_aarch64() {
    let fake = fake_ssh("aarch64");
    let out = host_add(&host_core(), &fake, &["host", "add", "dev", "me@dev"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(fake.log().contains("switchyard-runner-linux-arm64"));
}

#[test]
fn host_add_stops_without_registering_when_the_runner_for_the_arch_is_missing() {
    let fake = fake_ssh("x86_64");
    std::fs::remove_file(
        fake.dir
            .path()
            .join("runners/switchyard-runner-linux-amd64"),
    )
    .unwrap();
    let core = host_core();
    let out = host_add(&core, &fake, &["host", "add", "dev", "me@dev"]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("switchyard-runner-linux-amd64"));
    assert!(!fake.log().contains("scp"), "nothing was copied");
    assert!(
        !core
            .requests
            .lock()
            .unwrap()
            .iter()
            .any(|r| r["method"] == "hosts.add"),
        "the host was not registered"
    );
}

#[test]
fn host_add_refuses_a_target_that_looks_like_an_ssh_option() {
    let fake = fake_ssh("x86_64");
    let core = host_core();
    let out = host_add(&core, &fake, &["host", "add", "dev", "-oProxyCommand=evil"]);
    assert!(!out.status.success());
    assert!(fake.log().is_empty(), "ssh was never run");
}

#[test]
fn host_add_no_install_only_registers() {
    let fake = fake_ssh("x86_64");
    let core = host_core();
    let out = host_add(
        &core,
        &fake,
        &["host", "add", "dev", "me@dev", "--no-install"],
    );
    assert!(out.status.success());
    assert!(fake.log().is_empty());
}

#[test]
fn host_set_sends_only_the_named_programs_and_notices_a_core_that_ignores_them() {
    for core_knows in [true, false] {
        let core = fake_core(move |req| match req["method"].as_str().unwrap() {
            "hosts.list" => Reply::Result(json!([{"name": "dev", "ssh_target": "me@dev"}])),
            "hosts.add" => {
                let mut host = json!({"name": "dev", "ssh_target": "me@dev"});
                if core_knows {
                    host["claude_path"] = req["params"]["claude_path"].clone();
                }
                Reply::Result(host)
            }
            _ => Reply::Error(-32603, "unexpected"),
        });
        let args = ["host", "set", "dev", "--claude", "~/bin/claude"];
        let out = yard(&core.socket, &args, "", &[]);
        let said = String::from_utf8_lossy(&out.stderr).into_owned();
        assert_eq!(out.status.success(), core_knows, "{said}");
        assert_eq!(said.contains("older"), !core_knows, "{said}");
        let sent = core.requests.lock().unwrap().last().unwrap()["params"].clone();
        assert_eq!(
            sent,
            json!({"name": "dev", "ssh_target": "me@dev", "claude_path": "~/bin/claude"})
        );
        let unknown = yard(&core.socket, &["host", "set", "x", "--codex", ""], "", &[]);
        assert!(!unknown.status.success());
        let nothing = yard(&core.socket, &["host", "set", "dev"], "", &[]);
        assert!(!nothing.status.success());
    }
}

#[test]
fn host_set_sends_the_opencode_path_beside_the_others() {
    for core_knows in [true, false] {
        let core = fake_core(move |req| match req["method"].as_str().unwrap() {
            "hosts.list" => Reply::Result(json!([{"name": "dev", "ssh_target": "me@dev"}])),
            "hosts.add" => {
                let mut host = json!({"name": "dev", "ssh_target": "me@dev"});
                if core_knows {
                    for key in ["claude_path", "codex_path", "opencode_path"] {
                        host[key] = req["params"][key].clone();
                    }
                }
                Reply::Result(host)
            }
            _ => Reply::Error(-32603, "unexpected"),
        });
        let args = ["host", "set", "dev", "--opencode", "~/bin/opencode"];
        let out = yard(&core.socket, &args, "", &[]);
        let said = String::from_utf8_lossy(&out.stderr).into_owned();
        assert_eq!(out.status.success(), core_knows, "{said}");
        assert_eq!(said.contains("older"), !core_knows, "{said}");
        let sent = core.requests.lock().unwrap().last().unwrap()["params"].clone();
        assert_eq!(
            sent,
            json!({"name": "dev", "ssh_target": "me@dev", "opencode_path": "~/bin/opencode"})
        );
    }
    let core = fake_core(|req| match req["method"].as_str().unwrap() {
        "hosts.list" => Reply::Result(json!([{"name": "dev", "ssh_target": "me@dev"}])),
        "hosts.add" => Reply::Result(json!({
            "name": "dev",
            "ssh_target": "me@dev",
            "claude_path": req["params"]["claude_path"].clone(),
            "codex_path": req["params"]["codex_path"].clone(),
            "opencode_path": req["params"]["opencode_path"].clone(),
        })),
        _ => Reply::Error(-32603, "unexpected"),
    });
    let all = [
        "host",
        "set",
        "dev",
        "--claude",
        "~/bin/claude",
        "--codex",
        "~/bin/codex",
        "--opencode",
        "~/bin/opencode",
    ];
    assert!(yard(&core.socket, &all, "", &[]).status.success());
    let sent = core.requests.lock().unwrap().last().unwrap()["params"].clone();
    assert_eq!(sent["claude_path"], json!("~/bin/claude"));
    assert_eq!(sent["codex_path"], json!("~/bin/codex"));
    assert_eq!(sent["opencode_path"], json!("~/bin/opencode"));
}

#[test]
fn host_remove_drops_the_agents_only_when_asked_to() {
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let log = seen.clone();
    let core = fake_core(move |req| match req["method"].as_str().unwrap() {
        "hosts.remove" => {
            log.lock().unwrap().push(req["params"].clone());
            Reply::Result(json!({}))
        }
        _ => Reply::Error(-32603, "unexpected"),
    });
    let plain = yard(&core.socket, &["host", "remove", "dev"], "", &[]);
    assert!(plain.status.success());
    let lost = yard(
        &core.socket,
        &["host", "remove", "dev", "--drop-agents"],
        "",
        &[],
    );
    assert!(lost.status.success());
    let text = String::from_utf8_lossy(&lost.stdout);
    assert!(
        text.contains("removed dev") && text.contains("agents"),
        "{text}"
    );
    let calls = seen.lock().unwrap();
    assert_ne!(calls[0]["drop_agents"], json!(true), "{calls:?}");
    assert_eq!(calls[1]["drop_agents"], json!(true), "{calls:?}");
}

#[test]
fn host_add_says_what_to_do_when_it_is_interrupted_and_where_no_install_looks() {
    let fake = fake_ssh("x86_64");
    let core = host_core();
    let out = host_add(&core, &fake, &["host", "add", "dev", "me@dev"]);
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(said.contains("run the same command again"), "{said}");
    let help = yard(&core.socket, &["host", "add", "--help"], "", &[]);
    let help = String::from_utf8_lossy(&help.stdout);
    assert!(help.contains("~/.local/bin/switchyard-runner"), "{help}");
}

#[test]
fn plugins_and_skills_list_filter_by_kind_and_mark_code_running_parts() {
    let core = fake_core(|req| {
        assert_eq!(req["method"], "extensions.list");
        Reply::Result(json!([
            {"kind": "plugin", "agent": "claude", "scope": "user", "name": "alpha", "description": "d", "enabled": true, "runs_code": ["hooks"]},
            {"kind": "skill", "agent": "claude", "scope": "user", "name": "beta", "description": "s", "enabled": false, "runs_code": []}
        ]))
    });
    let plugins = yard(&core.socket, &["plugins", "list"], "", &[]);
    let text = String::from_utf8_lossy(&plugins.stdout).to_string();
    assert!(
        text.contains("alpha") && text.contains("[runs code]") && !text.contains("beta"),
        "{text}"
    );
    let skills = yard(&core.socket, &["skills", "list", "--json"], "", &[]);
    let v: Value = serde_json::from_slice(&skills.stdout).unwrap();
    assert_eq!(v.as_array().unwrap().len(), 1);
    assert_eq!(v[0]["name"], "beta");
}

#[test]
fn host_add_for_a_name_of_another_target_stops_before_the_host_is_touched() {
    let fake = fake_ssh("x86_64");
    let core = host_core_knowing("me@elsewhere", Reply::Error(-32603, "must not be called"));
    let out = host_add(&core, &fake, &["host", "add", "dev", "me@dev"]);
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains("dev") && err.contains("me@elsewhere") && err.contains("me@dev"),
        "{err}"
    );
    assert!(fake.log().is_empty(), "ssh was never run: {}", fake.log());
}

#[test]
fn host_add_for_the_same_target_updates_the_host() {
    let fake = fake_ssh("x86_64");
    fake.has_runner("0123");
    let core = host_core_knowing(
        "me@dev",
        Reply::Result(json!({"name": "dev", "ssh_target": "me@dev", "status": "connecting"})),
    );
    let out = host_add(&core, &fake, &["host", "add", "dev", "me@dev"]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(String::from_utf8_lossy(&out.stdout).contains("updated dev"));
    let requests = core.requests.lock().unwrap();
    let add = requests
        .iter()
        .find(|r| r["method"] == "hosts.add")
        .unwrap();
    assert!(add["params"]["link_key"].as_str().is_some(), "{add}");
    assert!(
        fake.log().contains("runner.prev"),
        "the earlier runner is kept meanwhile"
    );
    assert!(fake
        .log()
        .contains("rm -f .local/bin/switchyard-runner.prev"));
}

#[test]
fn a_failure_halfway_puts_the_earlier_runner_and_key_back() {
    let fake = fake_ssh("x86_64");
    fake.has_runner("0123456789abcdef");
    fake.fail_on("systemctl --user daemon-reload");
    let core = host_core_knowing("me@dev", Reply::Error(-32603, "must not be called"));
    let out = host_add(&core, &fake, &["host", "add", "dev", "me@dev"]);
    assert!(!out.status.success());
    let log = fake.log();
    assert!(
        log.contains("mv -f .local/bin/switchyard-runner.prev .local/bin/switchyard-runner"),
        "{log}"
    );
    let hashes = std::fs::read_to_string(fake.dir.path().join("calls.log.stdin")).unwrap();
    assert!(
        hashes.contains("0123456789abcdef"),
        "the earlier key was written back: {hashes}"
    );
    assert!(
        !core
            .requests
            .lock()
            .unwrap()
            .iter()
            .any(|r| r["method"] == "hosts.add"),
        "Core still has the earlier key"
    );
}

#[test]
fn when_core_refuses_the_host_the_earlier_runner_and_key_are_put_back() {
    let fake = fake_ssh("x86_64");
    fake.has_runner("0123456789abcdef");
    let core = host_core_knowing("me@dev", Reply::Error(-32005, "refused"));
    let out = host_add(&core, &fake, &["host", "add", "dev", "me@dev"]);
    assert!(!out.status.success());
    let log = fake.log();
    assert!(
        log.contains("mv -f .local/bin/switchyard-runner.prev .local/bin/switchyard-runner"),
        "{log}"
    );
    assert!(
        log.matches("systemctl --user restart").count() >= 2,
        "restarted again: {log}"
    );
}
