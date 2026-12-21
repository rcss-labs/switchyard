//! Runs the real `yard` binary against a fake Core on a temp socket.

use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixListener;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How the fake Core answers one request.
enum Reply {
    Result(Value),
    Error(i64, &'static str),
    Raw(&'static str),
    Silent,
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
                        Reply::Raw(s) => s.to_string(),
                        Reply::Silent => {
                            std::thread::sleep(Duration::from_secs(30));
                            return;
                        }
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

fn decision(out: &Output) -> String {
    assert_eq!(
        out.status.code(),
        Some(0),
        "hook check must exit 0; stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v = stdout_json(out);
    assert_eq!(v["hookSpecificOutput"]["hookEventName"], "PreToolUse");
    v["hookSpecificOutput"]["permissionDecision"]
        .as_str()
        .unwrap()
        .to_string()
}

const HOOK_STDIN: &str = r#"{"session_id":"claude-own-id","hook_event_name":"PreToolUse","cwd":"/work","tool_name":"Bash","tool_input":{"command":"ls"},"tool_use_id":"t1"}"#;

fn verdict(mode: &str) -> Reply {
    Reply::Result(json!({"mode": mode, "capability": "local_commands", "reason": "r"}))
}

#[test]
fn hook_check_maps_each_verdict_and_sends_the_right_request() {
    for (mode, want) in [("allow", "allow"), ("ask", "ask"), ("block", "deny")] {
        let core = fake_core(move |_| verdict(mode));
        let out = yard(
            &core.socket,
            &["hook", "check", "--session", "sy-1"],
            HOOK_STDIN,
            &[],
        );
        assert_eq!(decision(&out), want);
        let req = core.requests.lock().unwrap()[0].clone();
        assert_eq!(req["method"], "hook.check");
        assert_eq!(
            req["params"],
            json!({"session_id": "sy-1", "tool_name": "Bash", "tool_input": {"command": "ls"}, "cwd": "/work"}),
            "Switchyard's session id is used, not the CLI's"
        );
        // stdout is exactly one JSON line.
        assert_eq!(String::from_utf8_lossy(&out.stdout).lines().count(), 1);
    }
}

#[test]
fn codex_hook_check_allows_silently_denies_asks_and_exits_2_on_every_error() {
    for (mode, silent, wants) in [("allow", true, ""), ("ask", false, "retry"), ("block", false, "nope")] {
        let core = fake_core(move |_| Reply::Result(json!({"mode": mode, "capability": "local_commands", "reason": "nope"})));
        let out = yard(&core.socket, &["hook", "check", "--agent", "codex", "--session", "s"], HOOK_STDIN, &[]);
        assert_eq!(out.status.code(), Some(0), "{mode}");
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert_eq!(stdout.trim().is_empty(), silent, "{mode}: {stdout}");
        if !silent {
            let v: Value = serde_json::from_str(stdout.trim()).unwrap();
            assert_eq!(v["hookSpecificOutput"]["permissionDecision"], "deny");
            assert!(v["hookSpecificOutput"]["permissionDecisionReason"].as_str().unwrap().contains(wants));
        }
    }
    // Unreachable Core, bad stdin and a missing session all exit 2 with nothing on stdout.
    let gone = PathBuf::from("/tmp/yd-no-such-socket");
    let cases: [(&PathBuf, &[&str], &str); 3] = [
        (&gone, &["hook", "check", "--agent", "codex", "--session", "s"], HOOK_STDIN),
        (&gone, &["hook", "check", "--agent", "codex", "--session", "s"], "not json"),
        (&gone, &["hook", "check", "--agent", "codex"], HOOK_STDIN),
    ];
    for (socket, args, stdin) in cases {
        let out = yard(socket, args, stdin, &[]);
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert!(out.stdout.is_empty());
    }
}

#[test]
fn hook_check_takes_the_session_from_the_environment() {
    let core = fake_core(|_| verdict("allow"));
    let out = yard(
        &core.socket,
        &["hook", "check"],
        HOOK_STDIN,
        &[("SWITCHYARD_SESSION_ID", "from-env")],
    );
    assert_eq!(decision(&out), "allow");
    assert_eq!(
        core.requests.lock().unwrap()[0]["params"]["session_id"],
        "from-env"
    );
    let out = yard(
        &core.socket,
        &["hook", "check", "--session", "flag"],
        HOOK_STDIN,
        &[("SWITCHYARD_SESSION_ID", "from-env")],
    );
    assert_eq!(decision(&out), "allow");
    assert_eq!(
        core.requests.lock().unwrap()[1]["params"]["session_id"],
        "flag"
    );
}

#[test]
fn hook_check_denies_without_a_session() {
    let core = fake_core(|_| verdict("allow"));
    let out = yard(&core.socket, &["hook", "check"], HOOK_STDIN, &[]);
    assert_eq!(decision(&out), "deny");
    assert!(core.requests.lock().unwrap().is_empty());
}

#[test]
fn hook_check_denies_when_core_is_unreachable() {
    let out = yard(
        &PathBuf::from("/tmp/sy-no-such-socket"),
        &["hook", "check", "--session", "s"],
        HOOK_STDIN,
        &[],
    );
    assert_eq!(decision(&out), "deny");
}

#[test]
fn hook_check_denies_when_core_times_out() {
    let core = fake_core(|_| Reply::Silent);
    let started = Instant::now();
    let out = yard(
        &core.socket,
        &["hook", "check", "--session", "s", "--timeout-secs", "1"],
        HOOK_STDIN,
        &[],
    );
    assert_eq!(decision(&out), "deny");
    assert!(
        started.elapsed() < Duration::from_secs(4),
        "took {:?}",
        started.elapsed()
    );
}

#[test]
fn hook_check_denies_garbage_from_core() {
    let garbage: Vec<Reply> = vec![
        Reply::Raw("not json at all"),
        Reply::Raw("[]"),
        Reply::Raw(r#"{"jsonrpc":"2.0","id":1}"#),
        Reply::Raw(
            r#"{"jsonrpc":"2.0","id":99,"result":{"mode":"allow","capability":"aws_read","reason":"x"}}"#,
        ),
        Reply::Result(json!({"mode": "yes", "capability": "aws_read", "reason": "x"})),
        Reply::Result(json!({"mode": "allow"})),
        Reply::Result(json!("allow")),
        Reply::Result(json!(null)),
        Reply::Error(-32603, "not integrated: hook.check"),
        Reply::Raw(""),
    ];
    for reply in garbage {
        let reply = Mutex::new(Some(reply));
        let core = fake_core(move |_| reply.lock().unwrap().take().unwrap_or(Reply::Raw("x")));
        let out = yard(
            &core.socket,
            &["hook", "check", "--session", "s"],
            HOOK_STDIN,
            &[],
        );
        assert_eq!(decision(&out), "deny");
    }
}

#[test]
fn hook_check_denies_bad_stdin_without_calling_core() {
    let core = fake_core(|_| verdict("allow"));
    for stdin in ["", "garbage", "[]", "{}", r#"{"tool_name":"Bash"}"#] {
        let out = yard(
            &core.socket,
            &["hook", "check", "--session", "s"],
            stdin,
            &[],
        );
        assert_eq!(decision(&out), "deny", "stdin {stdin:?}");
    }
    assert!(core.requests.lock().unwrap().is_empty());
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

#[test]
fn attach_execs_the_argv_from_core() {
    let core = fake_core(|_| Reply::Result(json!({"argv": ["/bin/echo", "attached", "a b"]})));
    let out = yard(&core.socket, &["attach", "sy-1"], "", &[]);
    assert_eq!(String::from_utf8_lossy(&out.stdout), "attached a b\n");
    assert_eq!(
        core.requests.lock().unwrap()[0]["params"],
        json!({"id": "sy-1"})
    );
}

#[test]
fn attach_refuses_an_invalid_command() {
    for reply in [
        json!({"argv": []}),
        json!({"argv": [""]}),
        json!({"argv": ["x", 5]}),
        json!({}),
    ] {
        let core = fake_core(move |_| Reply::Result(reply.clone()));
        let out = yard(&core.socket, &["attach", "s"], "", &[]);
        assert_eq!(out.status.code(), Some(1));
    }
}

fn session_json() -> Value {
    json!({
        "id": "sy-1", "name": "fix thing", "agent": "claude", "host": "local", "workspace_kind": "scratch",
        "path": "/p", "tmux_target": "t", "policy": "balanced", "state": "running",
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
fn new_builds_the_create_request() {
    let core = fake_core(|_| Reply::Result(session_json()));
    let out = yard(
        &core.socket,
        &[
            "new",
            "--name",
            "n",
            "--repo",
            "/r",
            "--branch",
            "b",
            "--agent",
            "codex",
            "--host",
            "box",
            "--prompt",
            "hi",
            "--no-plan-first",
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
    assert_eq!(p["plan_first"], false);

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

#[test]
fn approve_and_deny_are_recorded_as_answered_from_the_terminal() {
    let core = fake_core(|_| Reply::Result(json!({})));
    yard(&core.socket, &["approve", "ap-1"], "", &[]);
    yard(&core.socket, &["approve", "ap-2", "--for-session"], "", &[]);
    yard(
        &core.socket,
        &["deny", "ap-3", "--note", "no thanks"],
        "",
        &[],
    );
    let reqs = core.requests.lock().unwrap().clone();
    assert_eq!(
        reqs[0]["params"],
        json!({"id": "ap-1", "decision": "once", "answered_from": "terminal", "note": null, "admin_token": null})
    );
    assert_eq!(reqs[1]["params"]["decision"], "session");
    assert_eq!(reqs[2]["params"]["decision"], "deny");
    assert_eq!(reqs[2]["params"]["note"], "no thanks");
}

#[test]
fn approve_always_needs_a_terminal() {
    let core = fake_core(|_| Reply::Result(json!({})));
    let out = yard(
        &core.socket,
        &["approve", "ap-1", "--always"],
        "always\n",
        &[],
    );
    assert_eq!(out.status.code(), Some(1));
    assert!(
        core.requests.lock().unwrap().is_empty(),
        "no unlock and no decision without a tty"
    );
}

#[test]
fn host_add_unlocks_then_sends_the_token() {
    let core = fake_core(|req| match req["method"].as_str().unwrap() {
        "admin.unlock" => {
            Reply::Result(json!({"admin_token": "tok", "expires_at": "2030-01-01T00:00:00Z"}))
        }
        _ => Reply::Result(json!({"name": "box", "ssh_target": "u@box", "status": "connecting"})),
    });
    let out = yard(&core.socket, &["host", "add", "box", "u@box"], "", &[]);
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let reqs = core.requests.lock().unwrap().clone();
    assert_eq!(reqs[0]["method"], "admin.unlock");
    assert_eq!(reqs[1]["method"], "hosts.add");
    assert_eq!(
        reqs[1]["params"],
        json!({"name": "box", "ssh_target": "u@box", "admin_token": "tok"})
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
        &["approve"],
        &["deny"],
        &["host"],
        &["host", "add"],
        &["host", "list"],
        &["host", "remove"],
        &["hook"],
        &["hook", "check"],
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
