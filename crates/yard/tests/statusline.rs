//! `yard statusline` as Claude Code runs it: the input on stdin, the line on stdout.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixListener;
use std::path::Path;
use std::process::{Command, Stdio};

/// (what it printed, its exit code)
fn statusline(home: &Path, socket: &Path, input: &str) -> (String, Option<i32>) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_yard"))
        .args(["statusline", "--session", "s-1", "--socket"])
        .arg(socket)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", home)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    let done = child.wait_with_output().unwrap();
    (String::from_utf8(done.stdout).unwrap(), done.status.code())
}

fn settings(folder: &Path, file: &str, command: &str) {
    std::fs::create_dir_all(folder.join(".claude")).unwrap();
    let text = serde_json::json!({"statusLine": {"type": "command", "command": command}});
    std::fs::write(folder.join(".claude").join(file), text.to_string()).unwrap();
}

#[test]
fn statusline_without_core_still_prints() {
    let dir = tempfile::tempdir().unwrap();
    let gone = dir.path().join("no.sock");
    // No command of the owner: nothing is printed.
    assert_eq!(
        statusline(dir.path(), &gone, "{}"),
        (String::new(), Some(0))
    );
    settings(
        dir.path(),
        "settings.json",
        "printf '\\033[32mmine\\033[0m\\ntwo'",
    );
    let (printed, code) = statusline(dir.path(), &gone, "{}");
    assert_eq!(
        (printed.as_str(), code),
        ("\u{1b}[32mmine\u{1b}[0m\ntwo", Some(0))
    );
}

#[test]
fn statusline_prints_what_the_owners_command_prints() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    let project = dir.path().join("a project");
    settings(&home, "settings.json", "echo user");
    // The command gets the same input.
    settings(&project, "settings.json", "echo project; cat");
    let socket = dir.path().join("core.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    let core = std::thread::spawn(move || {
        let mut said = Vec::new();
        for _ in 0..3 {
            let (stream, _) = listener.accept().unwrap();
            let mut line = String::new();
            BufReader::new(&stream).read_line(&mut line).unwrap();
            let request: serde_json::Value = serde_json::from_str(&line).unwrap();
            let answer = serde_json::json!({"jsonrpc": "2.0", "id": request["id"], "result": {}});
            writeln!(&stream, "{answer}").unwrap();
            said.push(request);
        }
        said
    });
    let input = serde_json::json!({"workspace": {"project_dir": project},
        "rate_limits": {"five_hour": {"used_percentage": 42, "resets_at": 1}}})
    .to_string();
    let (printed, _) = statusline(&home, &socket, &input);
    assert_eq!(printed, format!("project\n{input}"));

    settings(&project, "settings.local.json", "echo local; exit 3");
    assert_eq!(statusline(&home, &socket, &input), (String::new(), Some(0)));
    settings(&project, "settings.local.json", "sleep 30; echo late");
    let started = std::time::Instant::now();
    assert_eq!(statusline(&home, &socket, &input).0, "");
    assert!(started.elapsed().as_secs() < 10);

    let said = core.join().unwrap();
    assert_eq!(said[0]["method"], "hook.status_line");
    assert_eq!(said[0]["params"]["session_id"], "s-1");
    assert_eq!(
        said[0]["params"]["rate_limits"]["five_hour"]["used_percentage"],
        42
    );
    assert_eq!(said[0]["params"]["auto_continue"], true);
    assert_eq!(said[0]["params"]["problem"], serde_json::Value::Null);
    let problem = |at: usize| said[at]["params"]["problem"].as_str().unwrap().to_string();
    assert!(problem(1).contains("code 3"));
    assert!(problem(2).contains("longer than"));
}

#[test]
fn a_worktree_uses_the_local_settings_of_its_main_checkout() {
    let dir = tempfile::tempdir().unwrap();
    let main = dir.path().join("main");
    std::fs::create_dir_all(&main).unwrap();
    let git = |args: &[&str]| {
        let done = Command::new("git")
            .arg("-C")
            .arg(&main)
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(args)
            .output()
            .unwrap();
        assert!(done.status.success(), "{done:?}");
    };
    git(&["init", "-q"]);
    git(&["commit", "-q", "--allow-empty", "-m", "one"]);
    git(&["worktree", "add", "-q", "../tree", "-b", "work"]);
    settings(&main, "settings.local.json", "echo main-local");
    let input = serde_json::json!({"workspace": {"project_dir": dir.path().join("tree")}});
    let (printed, _) = statusline(dir.path(), &dir.path().join("no.sock"), &input.to_string());
    assert_eq!(printed, "main-local\n");
}
