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
    for (mode, silent, wants) in [
        ("allow", true, ""),
        ("ask", false, "retry"),
        ("block", false, "nope"),
    ] {
        let core = fake_core(move |_| {
            Reply::Result(json!({"mode": mode, "capability": "local_commands", "reason": "nope"}))
        });
        let out = yard(
            &core.socket,
            &["hook", "check", "--agent", "codex", "--session", "s"],
            HOOK_STDIN,
            &[],
        );
        assert_eq!(out.status.code(), Some(0), "{mode}");
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert_eq!(stdout.trim().is_empty(), silent, "{mode}: {stdout}");
        if !silent {
            let v: Value = serde_json::from_str(stdout.trim()).unwrap();
            assert_eq!(v["hookSpecificOutput"]["permissionDecision"], "deny");
            assert!(v["hookSpecificOutput"]["permissionDecisionReason"]
                .as_str()
                .unwrap()
                .contains(wants));
        }
    }
    // Unreachable Core, bad stdin and a missing session all exit 2 with nothing on stdout.
    let gone = PathBuf::from("/tmp/yd-no-such-socket");
    let cases: [(&PathBuf, &[&str], &str); 3] = [
        (
            &gone,
            &["hook", "check", "--agent", "codex", "--session", "s"],
            HOOK_STDIN,
        ),
        (
            &gone,
            &["hook", "check", "--agent", "codex", "--session", "s"],
            "not json",
        ),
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
    assert_eq!(reqs[1]["method"], "admin.unlock");
    assert_eq!(reqs[2]["method"], "hosts.add");
    assert_eq!(
        reqs[2]["params"],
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

// ---- connector set and host add ----

#[test]
fn connector_set_reads_the_token_from_stdin_and_never_from_argv() {
    let core = fake_core(|req| match req["method"].as_str().unwrap() {
        "admin.unlock" => Reply::Result(json!({"admin_token": "adm"})),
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
    assert_eq!(requests[1]["method"], "connectors.set_token");
    assert_eq!(
        requests[1]["params"],
        json!({"name": "github", "token": "ghp_secretvalue", "admin_token": "adm"})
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
        "admin.unlock" => Reply::Result(json!({"admin_token": "adm"})),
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
        "admin.unlock" => Reply::Result(json!({"admin_token": "adm"})),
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
        ["hosts.list", "admin.unlock", "hosts.add"],
        "asks first, registers only after the install"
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
            "admin.unlock" => Reply::Result(json!({"admin_token": "adm"})),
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
            json!({"name": "dev", "ssh_target": "me@dev", "admin_token": "adm",
                   "claude_path": "~/bin/claude"})
        );
        let unknown = yard(&core.socket, &["host", "set", "x", "--codex", ""], "", &[]);
        assert!(!unknown.status.success());
        let nothing = yard(&core.socket, &["host", "set", "dev"], "", &[]);
        assert!(!nothing.status.success());
    }
}

#[test]
fn host_remove_drops_the_agents_only_when_asked_to() {
    let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let log = seen.clone();
    let core = fake_core(move |req| match req["method"].as_str().unwrap() {
        "admin.unlock" => Reply::Result(json!({"admin_token": "adm"})),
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

// ---- hooks that wait for the owner (docs/direct-terminal.md, sections 3 and 4) ----

const PERMISSION_STDIN: &str = r#"{"session_id":"c","hook_event_name":"PermissionRequest","cwd":"/work","tool_name":"Bash","tool_input":{"command":"ls"}}"#;

fn permission_decision(out: &Output) -> Value {
    assert_eq!(
        out.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v = stdout_json(out);
    assert_eq!(
        v["hookSpecificOutput"]["hookEventName"],
        "PermissionRequest"
    );
    v["hookSpecificOutput"]["decision"].clone()
}

#[test]
fn permission_hook_returns_app_decision() {
    for (answer, message, behavior) in [("allow", None, "allow"), ("deny", Some("not now"), "deny")]
    {
        let core = fake_core(move |_| {
            let mut v = json!({"answer": answer});
            if let Some(m) = message {
                v["message"] = json!(m);
            }
            Reply::Result(v)
        });
        let out = yard(
            &core.socket,
            &[
                "hook",
                "permission",
                "--agent",
                "claude",
                "--session",
                "s",
                "--wait-seconds",
                "7",
            ],
            PERMISSION_STDIN,
            &[],
        );
        let d = permission_decision(&out);
        assert_eq!(d["behavior"], behavior);
        if let Some(m) = message {
            assert!(d["message"].as_str().unwrap().contains(m), "{d}");
        }
        let req = core.requests.lock().unwrap()[0].clone();
        assert_eq!(req["method"], "hook.permission");
        assert_eq!(req["params"]["session_id"], "s");
        assert_eq!(req["params"]["tool_name"], "Bash");
        assert_eq!(req["params"]["wait_seconds"], 7);
    }
}

#[test]
fn permission_hook_gives_up_before_timeout_without_deciding() {
    // "undecided" is the owner's own dialog's turn: nothing is printed, and never an allow.
    let core = fake_core(|_| Reply::Result(json!({"answer": "undecided"})));
    let out = yard(
        &core.socket,
        &["hook", "permission", "--session", "s"],
        PERMISSION_STDIN,
        &[],
    );
    assert_eq!(out.status.code(), Some(0));
    assert!(
        out.stdout.is_empty(),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
    // the default wait leaves a minute of the hook's own hour
    assert_eq!(
        core.requests.lock().unwrap()[0]["params"]["wait_seconds"],
        3540
    );
}

#[test]
fn core_unreachable_denies() {
    let gone = PathBuf::from("/tmp/yd-no-such-socket");
    let out = yard(
        &gone,
        &["hook", "permission", "--session", "s"],
        PERMISSION_STDIN,
        &[],
    );
    assert_eq!(permission_decision(&out)["behavior"], "deny");
    // a Core that stops answering is as good as gone, and the hook ends by itself
    let core = fake_core(|_| Reply::Silent);
    let started = Instant::now();
    let out = yard(
        &core.socket,
        &[
            "hook",
            "permission",
            "--session",
            "s",
            "--wait-seconds",
            "1",
        ],
        PERMISSION_STDIN,
        &[],
    );
    assert_eq!(permission_decision(&out)["behavior"], "deny");
    assert!(
        started.elapsed() < Duration::from_secs(20),
        "{:?}",
        started.elapsed()
    );
    // no session and bad input are denials too, without asking Core
    let out = yard(&core.socket, &["hook", "permission"], PERMISSION_STDIN, &[]);
    assert_eq!(permission_decision(&out)["behavior"], "deny");
    let out = yard(
        &core.socket,
        &["hook", "permission", "--session", "s"],
        "nope",
        &[],
    );
    assert_eq!(permission_decision(&out)["behavior"], "deny");
}

#[test]
fn codex_check_waits_then_allows_or_denies_with_note() {
    for (answer, message, silent, wants) in [
        ("allow", None, true, ""),
        (
            "deny",
            Some("use the other one"),
            false,
            "use the other one",
        ),
        ("undecided", None, false, "has not answered"),
    ] {
        let core = fake_core(move |req| {
            if req["method"] == "hook.check" {
                return Reply::Result(json!({"mode": "ask", "capability": "local_commands",
                    "reason": "r", "approval_id": "ap1"}));
            }
            let mut v = json!({"answer": answer});
            if let Some(m) = message {
                v["message"] = json!(m);
            }
            Reply::Result(v)
        });
        let out = yard(
            &core.socket,
            &[
                "hook",
                "check",
                "--agent",
                "codex",
                "--session",
                "s",
                "--wait-seconds",
                "30",
            ],
            HOOK_STDIN,
            &[],
        );
        assert_eq!(out.status.code(), Some(0), "{answer}");
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert_eq!(stdout.trim().is_empty(), silent, "{answer}: {stdout}");
        if !silent {
            let v: Value = serde_json::from_str(stdout.trim()).unwrap();
            assert_eq!(v["hookSpecificOutput"]["permissionDecision"], "deny");
            assert!(
                v["hookSpecificOutput"]["permissionDecisionReason"]
                    .as_str()
                    .unwrap()
                    .contains(wants),
                "{answer}: {v}"
            );
        }
        let reqs = core.requests.lock().unwrap().clone();
        assert_eq!(reqs[1]["method"], "hook.permission");
        assert_eq!(reqs[1]["params"]["approval_id"], "ap1");
    }
    // Core vanishing while the hook waits blocks the call (exit 2), it never lets it through.
    let core = fake_core(|req| {
        if req["method"] == "hook.check" {
            Reply::Result(json!({"mode": "ask", "capability": "local_commands",
                "reason": "r", "approval_id": "ap1"}))
        } else {
            Reply::Error(-32603, "gone")
        }
    });
    let out = yard(
        &core.socket,
        &[
            "hook",
            "check",
            "--agent",
            "codex",
            "--session",
            "s",
            "--wait-seconds",
            "30",
        ],
        HOOK_STDIN,
        &[],
    );
    assert_eq!(out.status.code(), Some(2));
    assert!(out.stdout.is_empty());
}

#[test]
fn codex_check_without_wait_still_denies_and_asks_to_retry() {
    let core = fake_core(|_| {
        Reply::Result(json!({"mode": "ask", "capability": "local_commands",
            "reason": "r", "approval_id": "ap1"}))
    });
    let out = yard(
        &core.socket,
        &["hook", "check", "--agent", "codex", "--session", "s"],
        HOOK_STDIN,
        &[],
    );
    assert_eq!(out.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&out.stdout).contains("retry"));
    assert_eq!(core.requests.lock().unwrap().len(), 1);
}

/// Codex lets a call go on when its hook is cut off, and the limit goes on while the computer
/// sleeps: an answer that is found only after waking up is too late, also an "allow".
#[test]
fn an_allow_found_after_the_limit_is_a_denial() {
    let core = fake_core(|req| {
        if req["method"] == "hook.check" {
            return Reply::Result(json!({"mode": "ask", "capability": "local_commands",
                "reason": "r", "approval_id": "ap1"}));
        }
        // The owner answers while the hook stands still.
        std::thread::sleep(Duration::from_secs(2));
        Reply::Result(json!({"answer": "allow"}))
    });
    let run = |stop_for: Option<Duration>| {
        let mut child = Command::new(env!("CARGO_BIN_EXE_yard"))
            .arg("--socket")
            .arg(&core.socket)
            .args(["hook", "check", "--agent", "codex", "--session", "s"])
            .args(["--wait-seconds", "3"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(HOOK_STDIN.as_bytes())
            .unwrap();
        if let Some(time) = stop_for {
            std::thread::sleep(Duration::from_secs(1));
            let pid = child.id() as i32;
            // SAFETY: stops and continues the child this test started.
            unsafe { libc::kill(pid, libc::SIGSTOP) };
            std::thread::sleep(time);
            // SAFETY: as above.
            unsafe { libc::kill(pid, libc::SIGCONT) };
        }
        child.wait_with_output().unwrap()
    };
    let out = run(None);
    assert_eq!(
        (out.status.code(), out.stdout.len()),
        (Some(0), 0),
        "allowed"
    );
    let out = run(Some(Duration::from_secs(14)));
    let denied =
        out.status.code() == Some(2) || String::from_utf8_lossy(&out.stdout).contains("\"deny\"");
    assert!(denied, "{out:?}");
}

/// A message sent while a host that was open for one call is still open: Core starts the agent
/// again with it, so the CLI must not take it now.
#[test]
fn a_prompt_that_core_holds_is_blocked() {
    let core = fake_core(|_| Reply::Result(json!({"block": "x.example is closed now"})));
    let stdin = r#"{"hook_event_name":"UserPromptSubmit","prompt":"next"}"#;
    let out = yard(
        &core.socket,
        &["hook", "event", "--session", "s"],
        stdin,
        &[],
    );
    assert_eq!(out.status.code(), Some(0));
    let v = stdout_json(&out);
    assert_eq!(v["decision"], "block");
    assert_eq!(v["reason"], "x.example is closed now");
    // Anything else says nothing.
    let core = fake_core(|_| Reply::Result(json!({})));
    let out = yard(
        &core.socket,
        &["hook", "event", "--session", "s"],
        stdin,
        &[],
    );
    assert!(out.stdout.is_empty());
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
fn host_add_asks_for_the_password_before_the_host_is_touched() {
    let fake = fake_ssh("x86_64");
    let core = fake_core(|req| match req["method"].as_str().unwrap() {
        "hosts.list" => Reply::Result(json!([])),
        "admin.unlock" => Reply::Error(-32002, "cancelled"),
        _ => Reply::Error(-32603, "unexpected"),
    });
    let out = host_add(&core, &fake, &["host", "add", "dev", "me@dev"]);
    assert!(!out.status.success());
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
