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

fn yard(home: &Path, socket: &Path) -> std::process::Child {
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
    child.stdin.take().unwrap().write_all(b"{}").unwrap();
    child
}

#[test]
fn a_child_in_the_background_does_not_lose_what_was_printed() {
    let dir = tempfile::tempdir().unwrap();
    settings(dir.path(), "settings.json", "echo mine; sleep 5 &");
    let gone = dir.path().join("no.sock");
    let started = std::time::Instant::now();
    assert_eq!(statusline(dir.path(), &gone, "{}").0, "mine\n");
    assert!(started.elapsed().as_secs() < 4);
}

/// Claude Code ends a status line that is out of date.
#[test]
fn a_cancelled_status_line_ends_the_owners_command() {
    let dir = tempfile::tempdir().unwrap();
    let pid_file = dir.path().join("pid");
    let command = format!("sleep 30 & echo $! > '{}'; wait", pid_file.display());
    settings(dir.path(), "settings.json", &command);
    let mut child = yard(dir.path(), &dir.path().join("no.sock"));
    let soon = |check: &mut dyn FnMut() -> bool| {
        for _ in 0..500 {
            if check() {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        false
    };
    let mut sleeper = 0;
    assert!(soon(&mut || {
        let text = std::fs::read_to_string(&pid_file).unwrap_or_default();
        sleeper = text.trim().parse::<i32>().unwrap_or(0);
        text.ends_with('\n')
    }));
    // SAFETY: the process this test started.
    unsafe { libc::kill(child.id() as i32, libc::SIGTERM) };
    child.wait().unwrap();
    // SAFETY: signal 0 only asks whether the process is there.
    assert!(soon(&mut || unsafe { libc::kill(sleeper, 0) } != 0));
}

#[test]
fn a_silent_core_does_not_hold_the_line_back() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("core.sock");
    let _listener = UnixListener::bind(&socket).unwrap();
    let started = std::time::Instant::now();
    yard(dir.path(), &socket).wait().unwrap();
    let took = started.elapsed();
    assert!(took < std::time::Duration::from_millis(900), "{took:?}");
}

#[test]
fn a_git_that_hangs_does_not_hold_the_status_line() {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("tree");
    let bin = dir.path().join("bin");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::create_dir_all(&bin).unwrap();
    // As in a worktree, where git is asked for the main checkout.
    std::fs::write(project.join(".git"), "gitdir: /nowhere").unwrap();
    std::fs::write(bin.join("git"), "#!/bin/sh\nexec sleep 30\n").unwrap();
    let mode = std::os::unix::fs::PermissionsExt::from_mode(0o755);
    std::fs::set_permissions(bin.join("git"), mode).unwrap();
    settings(&project, "settings.local.json", "echo mine");
    let mut child = Command::new(env!("CARGO_BIN_EXE_yard"))
        .args(["statusline", "--session", "s-1", "--socket"])
        .arg(dir.path().join("no.sock"))
        .env_clear()
        .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
        .env("HOME", dir.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let input = serde_json::json!({"workspace": {"project_dir": project}}).to_string();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    let started = std::time::Instant::now();
    let done = child.wait_with_output().unwrap();
    assert!(started.elapsed().as_secs() < 5, "{:?}", started.elapsed());
    assert_eq!(String::from_utf8_lossy(&done.stdout), "mine\n");
}
