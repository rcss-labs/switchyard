//! The real `yard run`, on a real pty, against the real Core with fake CLIs.

#[path = "../../core/tests/common/mod.rs"]
mod common;

use common::direct::{
    file, id_of, rig, rig_with, until, with_secret, RemoteHost, Rig, MARKER_SECRET,
};
use serde_json::{json, Value};
use std::io::Read;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::{Arc, Mutex};

struct Yard {
    child: Child,
    /// The terminal's other end; dropping it closes the terminal.
    master: Option<std::fs::File>,
    shown: Arc<Mutex<Vec<u8>>>,
}

fn yard(rig: &Rig, args: &[&str], client_id: Option<&str>) -> Yard {
    let (mut master, mut slave) = (0, 0);
    // SAFETY: valid out-pointers; name, modes and size may be null.
    let rc = unsafe {
        libc::openpty(
            &mut master,
            &mut slave,
            std::ptr::null_mut(),
            std::ptr::null_mut::<u8>() as _,
            std::ptr::null_mut::<u8>() as _,
        )
    };
    assert_eq!(rc, 0);
    // SAFETY: both were just opened and belong to nobody else; no child may inherit them.
    let (master, slave) = unsafe {
        libc::fcntl(master, libc::F_SETFD, libc::FD_CLOEXEC);
        libc::fcntl(slave, libc::F_SETFD, libc::FD_CLOEXEC);
        (OwnedFd::from_raw_fd(master), OwnedFd::from_raw_fd(slave))
    };
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_yard"));
    cmd.arg("--socket")
        .arg(&rig.cfg.socket_path)
        .args(args)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", &rig.cfg.home)
        .env("TERM", "xterm-256color")
        .env("OF_THE_TERMINAL", "yes")
        .stdin(Stdio::from(slave.try_clone().unwrap()))
        .stdout(Stdio::from(slave.try_clone().unwrap()))
        .stderr(Stdio::from(slave));
    if let Some(id) = client_id {
        cmd.env("SWITCHYARD_CLIENT_ID", id);
    }
    // SAFETY: only async-signal-safe calls.
    unsafe {
        cmd.pre_exec(|| {
            libc::setsid();
            libc::ioctl(0, libc::TIOCSCTTY as _, 0);
            Ok(())
        });
    }
    let child = cmd.spawn().unwrap();
    let master = std::fs::File::from(master);
    // Not blocking, so that the reader holds no reference that would keep the terminal open.
    // SAFETY: flags of our own descriptor.
    unsafe { libc::fcntl(master.as_raw_fd(), libc::F_SETFL, libc::O_NONBLOCK) };
    Yard {
        child,
        master: Some(master),
        shown: Default::default(),
    }
}

impl Yard {
    /// Reads what the terminal shows, as an app does: a full terminal would block its programs.
    fn drain(&mut self) {
        let mut buf = [0u8; 4096];
        while let Some(Ok(n @ 1..)) = self.master.as_mut().map(|m| m.read(&mut buf)) {
            self.shown.lock().unwrap().extend_from_slice(&buf[..n]);
        }
    }

    fn text(&mut self) -> String {
        self.drain();
        String::from_utf8_lossy(&self.shown.lock().unwrap()).into_owned()
    }

    async fn ended(&mut self) -> ExitStatus {
        let mut status = None;
        until("yard run ends", || {
            self.drain();
            status = self.child.try_wait().unwrap();
            status.is_some()
        })
        .await;
        status.unwrap()
    }
}

impl Drop for Yard {
    fn drop(&mut self) {
        let _ = self.child.kill();
        // On macOS a process does not end while its terminal still holds something unread.
        self.master.take();
        let _ = self.child.wait();
    }
}

fn starts(s: &serde_json::Value) -> usize {
    file(s, "starts.log").matches("\n--\n").count()
}

fn cli_pid(rig: &Rig, id: &str) -> i32 {
    let text = std::fs::read_to_string(rig.cfg.data_dir.join(format!("runs/{id}.json"))).unwrap();
    let v: serde_json::Value = serde_json::from_str(&text).unwrap();
    v["run"]["process"]["pid"].as_i64().unwrap() as i32
}

fn alive(pid: i32) -> bool {
    // SAFETY: signal 0 only asks whether the process exists.
    unsafe { libc::kill(pid, 0) == 0 }
}

#[tokio::test]
async fn an_agent_starts_in_its_terminal_and_is_stopped_by_core() {
    let mut rig = rig_with(|c| with_secret(c)).await;
    let s = rig.scratch(json!({"first_prompt": "add it"})).await;
    let id = id_of(&s);
    let mut y = yard(&rig, &["run", &id], Some("some-app"));
    rig.wait_terminal(&id, "elsewhere").await;
    until("the CLI is up", || starts(&s) == 1).await;
    let env = file(&s, "env.log");
    assert!(env.contains(&format!("MARKER_TOKEN={MARKER_SECRET}")));
    assert!(env.contains("TERM=xterm-256color"));
    assert!(env.contains("OF_THE_TERMINAL=yes"), "{env}");

    rig.ok("sessions.discard", json!({"id": id})).await;
    y.ended().await;
    assert_eq!(rig.session(&id).await["state"], "done");
    assert!(!y.text().contains(MARKER_SECRET));
}

#[tokio::test]
async fn an_agent_outlives_a_core_restart_and_ends_with_its_terminal() {
    let mut rig = rig().await;
    let s = rig.scratch(json!({"first_prompt": "x"})).await;
    let id = id_of(&s);
    let mut y = yard(&rig, &["run", &id], None);
    until("the CLI is up", || starts(&s) == 1).await;
    rig.wait_terminal(&id, "elsewhere").await;
    rig.event(&id, "UserPromptSubmit", json!({"prompt": "x"}))
        .await;
    until("the CLI is reported", || {
        let text = std::fs::read_to_string(rig.cfg.data_dir.join(format!("runs/{id}.json")));
        text.unwrap().contains("\"pid\"")
    })
    .await;
    let pid = cli_pid(&rig, &id);
    rig.stop_core().await;
    rig.start_core().await;
    // Longer than the adoption window: it was found again, and nothing was swept.
    tokio::time::sleep(std::time::Duration::from_secs(3)).await;
    assert!(alive(pid));
    let now = rig.session(&id).await;
    assert_eq!(now["state"], "running", "{now}");
    assert!(now.get("interruption").is_none(), "{now}");
    assert_eq!(rig.claim_error(&id, json!({})).await.0, -32005);

    drop(y.master.take());
    y.ended().await;
    let now = rig
        .wait_for(&id, "interrupted", |s| s.get("interruption").is_some())
        .await;
    assert_eq!(now["interruption"]["cause"], "terminal_closed", "{now}");
    assert_eq!(now["waiting_reason"], "interrupted");
    assert!(!alive(pid));
}

/// The hooks of an agent that an earlier version started call `yard` commands that no longer
/// exist, and each such call would be refused. It is ended and comes back with its conversation.
#[tokio::test]
async fn an_agent_of_an_earlier_version_is_started_again_with_its_conversation() {
    let mut rig = rig().await;
    let s = rig.scratch(json!({"first_prompt": "x"})).await;
    let id = id_of(&s);
    let mut y = yard(&rig, &["run", &id], None);
    until("the CLI is up", || starts(&s) == 1).await;
    rig.wait_terminal(&id, "elsewhere").await;
    rig.event(&id, "UserPromptSubmit", json!({"prompt": "x"}))
        .await;
    let record = rig.cfg.data_dir.join(format!("runs/{id}.json"));
    until("the CLI is reported", || {
        std::fs::read_to_string(&record)
            .unwrap()
            .contains("\"pid\"")
    })
    .await;
    let pid = cli_pid(&rig, &id);
    rig.stop_core().await;
    let mut run: Value = serde_json::from_slice(&std::fs::read(&record).unwrap()).unwrap();
    let version = run["run"].as_object_mut().unwrap().remove("version");
    assert!(version.is_some(), "{run}");
    std::fs::write(&record, run.to_string()).unwrap();
    rig.start_core().await;
    y.ended().await;
    assert!(!alive(pid));
    let now = rig
        .wait_for(&id, "interrupted", |s| s.get("interruption").is_some())
        .await;
    assert_eq!(now["interruption"]["cause"], "update", "{now}");
    assert_eq!(now["waiting_reason"], "interrupted", "{now}");

    let _again = yard(&rig, &["run", &id], None);
    until("the CLI is up again", || starts(&s) == 2).await;
    assert!(file(&s, "argv.log").contains("--resume"));
}

#[tokio::test]
async fn another_terminal_takes_an_agent_over() {
    let mut rig = rig().await;
    let s = rig.scratch(json!({"first_prompt": "x"})).await;
    let id = id_of(&s);
    let mut first = yard(&rig, &["run", &id], None);
    until("the CLI is up", || starts(&s) == 1).await;
    rig.event(&id, "Stop", json!({})).await;

    let mut refused = yard(&rig, &["run", &id], None);
    assert!(!refused.ended().await.success());
    assert!(
        refused.text().contains("another terminal"),
        "{}",
        refused.text()
    );

    let mut second = yard(&rig, &["attach", &id], None);
    first.ended().await;
    until("it runs in the second terminal", || starts(&s) == 2).await;
    assert!(
        second.child.try_wait().unwrap().is_none(),
        "{}",
        second.text()
    );
    assert!(file(&s, "argv.log").contains("--resume"));
    rig.wait_terminal(&id, "elsewhere").await;
}

#[tokio::test]
async fn a_killed_yard_run_leaves_no_second_agent() {
    let mut rig = rig().await;
    let s = rig.scratch(json!({"first_prompt": "x"})).await;
    let id = id_of(&s);
    let mut y = yard(&rig, &["run", &id], None);
    until("the CLI is up", || starts(&s) == 1).await;
    until("the CLI is reported", || {
        let text = std::fs::read_to_string(rig.cfg.data_dir.join(format!("runs/{id}.json")));
        text.unwrap().contains("\"pid\"")
    })
    .await;
    let pid = cli_pid(&rig, &id);
    let _terminal = y.master.take();
    y.child.kill().unwrap();
    y.child.wait().unwrap();
    rig.wait_for(&id, "interrupted", |s| s.get("interruption").is_some())
        .await;
    assert!(!alive(pid));
    assert!(Path::new(s["path"].as_str().unwrap()).exists());
}

/// Both ends for real: `yard run` here, ssh (a fake), `yard run --host` and the Runner there.
#[tokio::test]
async fn an_agent_on_another_computer_runs_in_the_terminal_here() {
    let mut host = None;
    let mut rig = rig_with(|c| {
        let root = c.home.parent().unwrap().to_path_buf();
        c.ssh_binary = RemoteHost::ssh(&root);
        host = Some(RemoteHost::start(&root, env!("CARGO_BIN_EXE_yard")));
        with_secret(c);
    })
    .await;
    rig.add_host("box").await;
    let s = rig
        .scratch(json!({"host": "box", "first_prompt": "x"}))
        .await;
    let id = id_of(&s);
    let mut y = yard(&rig, &["run", &id], None);
    until("the CLI is up there", || starts(&s) == 1).await;
    rig.wait_terminal(&id, "elsewhere").await;
    let env = file(&s, "env.log");
    assert!(env.contains(&format!("MARKER_TOKEN={MARKER_SECRET}")));
    assert!(env.contains("TERM=xterm-256color"), "{env}");
    let home = host.as_ref().unwrap().home.display().to_string();
    assert!(env.contains(&format!("HOME={home}\n")), "{env}");
    assert!(!y.text().contains(MARKER_SECRET));

    // It ends by itself: the owner sees how, not that a connection was lost.
    let dir = Path::new(s["path"].as_str().unwrap()).join(".switchyard");
    std::fs::write(dir.join("exit"), "0").unwrap();
    y.ended().await;
    let now = rig
        .wait_for(&id, "over", |s| {
            s["terminal"].is_null() || s["terminal"] == "none"
        })
        .await;
    assert!(now.get("interruption").is_none(), "{now}");
}

/// The Runner (or the other computer) ends the agent while ssh is healthy.
#[tokio::test]
async fn an_agent_that_is_stopped_on_its_host_comes_back_in_the_same_terminal() {
    let mut host = None;
    let mut rig = rig_with(|c| {
        let root = c.home.parent().unwrap().to_path_buf();
        c.ssh_binary = RemoteHost::ssh(&root);
        host = Some(RemoteHost::start(&root, env!("CARGO_BIN_EXE_yard")));
    })
    .await;
    rig.add_host("box").await;
    let s = rig
        .scratch(json!({"host": "box", "first_prompt": "x"}))
        .await;
    let id = id_of(&s);
    let mut y = yard(&rig, &["run", &id], None);
    until("the CLI is up there", || starts(&s) == 1).await;
    rig.wait_terminal(&id, "elsewhere").await;
    // The fake ssh becomes `yard run --host`, so it is what this side knows as its CLI.
    // SAFETY: a signal to a process below the terminal this test started.
    unsafe { libc::kill(cli_pid(&rig, &id), libc::SIGTERM) };
    until("the CLI is up there again", || starts(&s) == 2).await;
    let now = rig
        .wait_for(&id, "running again", |s| {
            s["terminal"] == "elsewhere" && s.get("interruption").is_none()
        })
        .await;
    assert_ne!(now["state"], "failed", "{now}");
    assert!(y.text().contains("Reconnecting"), "{}", y.text());
}

/// A dead ssh says nothing about the agent on the host, whatever killed it.
#[tokio::test]
async fn an_agent_whose_ssh_was_killed_comes_back_after_the_old_one_is_gone() {
    let mut host = None;
    let mut rig = rig_with(|c| {
        let root = c.home.parent().unwrap().to_path_buf();
        c.ssh_binary = RemoteHost::ssh(&root);
        host = Some(RemoteHost::start(&root, env!("CARGO_BIN_EXE_yard")));
        // Here ssh is a process of its own, which can die while `yard run --host` goes on.
        let script = std::fs::read_to_string(&c.ssh_binary).unwrap();
        assert!(script.contains("exec env -i"));
        std::fs::write(&c.ssh_binary, script.replace("exec env -i", "env -i")).unwrap();
    })
    .await;
    rig.add_host("box").await;
    for signal in [libc::SIGKILL, libc::SIGTERM, libc::SIGHUP] {
        let s = rig
            .scratch(json!({"host": "box", "first_prompt": "x"}))
            .await;
        let id = id_of(&s);
        let mut y = yard(&rig, &["run", &id], None);
        until("the CLI is up there", || starts(&s) == 1).await;
        rig.wait_terminal(&id, "elsewhere").await;
        let old: i32 = file(&s, "pids.log").trim().parse().unwrap();
        // SAFETY: a signal to a process below the terminal this test started.
        unsafe { libc::kill(cli_pid(&rig, &id), signal) };
        until("the CLI is up there again", || {
            let again = starts(&s) == 2;
            assert!(!(again && alive(old)), "two agents on one conversation");
            again
        })
        .await;
        let now = rig
            .wait_for(&id, "running again", |s| {
                s["terminal"] == "elsewhere" && s.get("interruption").is_none()
            })
            .await;
        assert_ne!(now["state"], "failed", "{signal}: {now}");
        assert!(y.text().contains("Reconnecting"), "{}", y.text());
    }
}

/// The Runner drops an offer with the link it came over: it holds secrets. The terminal that was
/// about to claim it has to get another one.
#[tokio::test]
async fn an_agent_starts_although_the_link_was_lost_between_its_offer_and_its_claim() {
    let mut host = None;
    let mut rig = rig_with(|c| {
        let root = c.home.parent().unwrap().to_path_buf();
        c.ssh_binary = RemoteHost::ssh(&root);
        host = Some(RemoteHost::start(&root, env!("CARGO_BIN_EXE_yard")));
        // The first `yard run --host` comes late; the link says which process it is.
        let script = std::fs::read_to_string(&c.ssh_binary).unwrap();
        let dir = root.display();
        let late = format!(
            "[ -f '{dir}/go' ] || {{ touch '{dir}/late'; \
             while [ ! -f '{dir}/go' ]; do sleep 0.05; done; }}\n    exec env -i"
        );
        let script = script.replace("exec env -i", &late).replace(
            "exec python3",
            &format!("echo $$ > '{dir}/link'\nexec python3"),
        );
        std::fs::write(&c.ssh_binary, script).unwrap();
    })
    .await;
    rig.add_host("box").await;
    let s = rig
        .scratch(json!({"host": "box", "first_prompt": "add it"}))
        .await;
    let id = id_of(&s);
    let mut y = yard(&rig, &["run", &id], None);
    let (late, link) = (rig.root.join("late"), rig.root.join("link"));
    until("ssh is on its way", || late.exists()).await;
    let old = std::fs::read_to_string(&link).unwrap();
    // SAFETY: a signal to the fake ssh of the link, which this test's Core started.
    unsafe { libc::kill(old.trim().parse().unwrap(), libc::SIGKILL) };
    until("the link is back", || {
        std::fs::read_to_string(&link).is_ok_and(|new| !new.trim().is_empty() && new != old)
    })
    .await;
    rig.wait_host("box", "connected").await;
    std::fs::write(rig.root.join("go"), "").unwrap();
    until("the CLI is up there", || starts(&s) == 1).await;
    let now = rig
        .wait_for(&id, "running", |s| {
            s["terminal"] == "elsewhere" && s.get("interruption").is_none()
        })
        .await;
    assert_ne!(now["state"], "failed", "{now}: {}", y.text());
    let args = file(&s, "argv.log");
    assert!(args.contains("add it"), "its first message: {args}");
    assert!(!args.contains("--resume"), "{args}");
}

/// Sends one request line on a connection of its own and prints the line that comes back. It gives
/// up after `patience` seconds.
fn send_line(socket: &Path, patience: u32, method: &str, params: Value) -> String {
    let request = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
    format!(
        "perl -MIO::Socket::UNIX -e '$s=IO::Socket::UNIX->new(Peer=>$ARGV[0]) or die; \
         print $s \"$ARGV[1]\\n\"; alarm {patience}; print scalar <$s>' '{}' '{request}'\n",
        socket.display()
    )
}

/// The agent of session `s` runs `script` as its own child.
fn agent_runs(s: &Value, script: &str) {
    let dir = Path::new(s["path"].as_str().unwrap()).join(".switchyard");
    let _ = std::fs::remove_file(dir.join("did"));
    std::fs::write(dir.join("do.tmp"), script).unwrap();
    std::fs::rename(dir.join("do.tmp"), dir.join("do")).unwrap();
}

async fn agent_did(s: &Value) -> String {
    until("the agent ran it", || !file(s, "did").is_empty()).await;
    file(s, "did")
}

/// A scratch agent with a real `yard run` of its own.
async fn running_agent(rig: &mut Rig) -> (Value, String, Yard) {
    let s = rig.scratch(json!({"first_prompt": "x"})).await;
    let id = id_of(&s);
    let y = yard(rig, &["run", &id], None);
    until("the CLI is up", || starts(&s) == 1).await;
    rig.wait_terminal(&id, "elsewhere").await;
    // Core forgets the questions of a session when its run is reported as started.
    let record = rig.cfg.data_dir.join(format!("runs/{id}.json"));
    until("the CLI is reported", || {
        std::fs::read_to_string(&record).is_ok_and(|text| text.contains("\"pid\""))
    })
    .await;
    (s, id, y)
}

async fn permission(rig: &mut Rig, id: &str) -> String {
    let payload = json!({"tool_name": "Bash", "tool_input": {"command": "make"}});
    let answer = rig.event(id, "PermissionRequest", payload).await;
    answer["question_id"].as_str().unwrap().to_string()
}

/// The owner's yes, once Core has seen the hook that waits.
async fn owner_says_yes(rig: &mut Rig, id: &str, question: &str) {
    let params = json!({"id": id, "question_id": question, "answer": {"yes": {}}});
    for _ in 0..400 {
        let r = rig.client.call(1, "sessions.answer", params.clone()).await;
        if r["error"]["code"] != -32010 {
            assert!(r.get("error").is_none(), "{r}");
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    panic!("no hook ever waited");
}

#[tokio::test]
async fn one_agent_cannot_answer_close_or_take_anothers_question() {
    let mut rig = rig().await;
    let (a, _, _ya) = running_agent(&mut rig).await;
    let (bs, b, _yb) = running_agent(&mut rig).await;
    let q = permission(&mut rig, &b).await;
    let socket = rig.cfg.socket_path.clone();
    let script = [
        send_line(
            &socket,
            10,
            "sessions.answer",
            json!({"id": b, "question_id": q, "answer": {"yes": {}}}),
        ),
        send_line(
            &socket,
            10,
            "hook.answer",
            json!({"session_id": b, "question_id": q, "over": true}),
        ),
        // A call that was taken would be held; this one has 2 s to be refused.
        send_line(
            &socket,
            2,
            "hook.answer",
            json!({"session_id": b, "question_id": q}),
        ),
    ]
    .concat();
    agent_runs(&a, &script);
    let did = agent_did(&a).await;
    assert_eq!(did.matches("\"code\":-32014").count(), 3, "{did}");
    let now = rig.session(&b).await;
    assert_eq!(now["question"]["id"], q.as_str(), "{now}");
    // Still open: the owner's yes reaches the hook of its own run.
    agent_runs(
        &bs,
        &send_line(
            &socket,
            30,
            "hook.answer",
            json!({"session_id": b, "question_id": q}),
        ),
    );
    owner_says_yes(&mut rig, &b, &q).await;
    let did = agent_did(&bs).await;
    assert!(did.contains("\"output\""), "{did}");
}

#[tokio::test]
async fn a_process_below_its_run_still_gets_the_yes() {
    let mut rig = rig().await;
    let (s, id, _y) = running_agent(&mut rig).await;
    let q = permission(&mut rig, &id).await;
    let params = json!({"session_id": id, "question_id": q});
    agent_runs(
        &s,
        &send_line(&rig.cfg.socket_path, 30, "hook.answer", params),
    );
    owner_says_yes(&mut rig, &id, &q).await;
    let did = agent_did(&s).await;
    assert!(did.contains("\"output\""), "{did}");
}

#[tokio::test]
async fn an_adopted_run_can_still_wait() {
    let mut rig = rig().await;
    let (s, id, _y) = running_agent(&mut rig).await;
    rig.event(&id, "UserPromptSubmit", json!({"prompt": "x"}))
        .await;
    rig.stop_core().await;
    rig.start_core().await;
    // Longer than the adoption window.
    tokio::time::sleep(std::time::Duration::from_secs(3)).await;
    let q = permission(&mut rig, &id).await;
    let params = json!({"session_id": id, "question_id": q});
    agent_runs(
        &s,
        &send_line(&rig.cfg.socket_path, 30, "hook.answer", params),
    );
    owner_says_yes(&mut rig, &id, &q).await;
    let did = agent_did(&s).await;
    assert!(did.contains("\"output\""), "{did}");
}

#[tokio::test]
async fn an_agent_opened_from_an_agents_process_is_always_told() {
    let mut rig = rig().await;
    let (s, _, _y) = running_agent(&mut rig).await;
    let mut listener = common::Client::connect(&rig.cfg.socket_path).await;
    listener.call(1, "events.subscribe", Value::Null).await;
    let socket = rig.cfg.socket_path.clone();
    let by_t = json!({"agent": "t", "host": "local"});

    let asked = json!({"name": "api-fix", "agent": "codex", "workspace": {"kind": "scratch"}});
    agent_runs(&s, &send_line(&socket, 20, "sessions.create", asked));
    let answer: Value = serde_json::from_str(&agent_did(&s).await).unwrap();
    assert_eq!(answer["result"]["opened_by"], by_t, "{answer}");
    let said = common::direct::notices(&mut listener, "agent_opened", 1).await;
    assert_eq!(said, ["t opened the Codex agent api-fix"]);

    // The one that asks is the opener, whatever the call names.
    let asked = json!({"opener": "no-such", "name": "second", "workspace": {"kind": "scratch"}});
    agent_runs(&s, &send_line(&socket, 20, "agents.open", asked));
    let answer: Value = serde_json::from_str(&agent_did(&s).await).unwrap();
    assert_eq!(answer["result"]["opened_by"], by_t, "{answer}");
    let said = common::direct::notices(&mut listener, "agent_opened", 1).await;
    assert_eq!(said, ["t opened the Claude Code agent second"]);

    let before = rig.ok("sessions.list", Value::Null).await;
    let asked = json!({"agent": "opencode", "workspace": {"kind": "scratch"}});
    agent_runs(&s, &send_line(&socket, 20, "sessions.create", asked));
    let answer: Value = serde_json::from_str(&agent_did(&s).await).unwrap();
    assert_eq!(
        answer["error"]["message"],
        "An agent cannot open an OpenCode agent. Name another one with --agent, or ask the \
         owner to open it in Switchyard.",
        "{answer}"
    );
    let after = rig.ok("sessions.list", Value::Null).await;
    assert_eq!(
        after.as_array().unwrap().len(),
        before.as_array().unwrap().len(),
        "{after}"
    );
}
