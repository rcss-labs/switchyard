//! `tunnels.*`. The `ssh` is a script that hands a tunnel to this test program itself, started
//! again (`stand_in_ssh`), which binds the local port it is given. The link to the "other
//! computer" is the real Runner behind a fake ssh. No real host is ever reached.

mod common;

use common::direct::{config, rig_with, start_core, RemoteHost, Rig};
use common::{Client, PATIENCE};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};
use switchyard_proto::error_code;

/// Not a test: the `ssh` of a tunnel, when `STAND_IN_SSH` holds its arguments. As OpenSSH 10.6
/// does it (seen against a server of its own): with `-M` it is a master that opens nothing until
/// a client with `-O forward` asks it to through its socket.
#[test]
fn stand_in_ssh() {
    let Ok(args) = std::env::var("STAND_IN_SSH") else {
        return;
    };
    let dir = PathBuf::from(std::env::var_os("STAND_IN_DIR").unwrap());
    let words: Vec<&str> = args.split(' ').collect();
    let after = |flag: &str| words[words.iter().position(|w| *w == flag).unwrap() + 1];
    let socket = after("-S");
    if words.contains(&"-O") {
        let port = after("-L").split(':').nth(1).unwrap();
        let Ok(mut master) = UnixStream::connect(socket) else {
            eprintln!("Control socket connect({socket}): No such file or directory");
            std::process::exit(255);
        };
        writeln!(master, "{port}").unwrap();
        let mut answer = String::new();
        master.read_to_string(&mut answer).unwrap();
        if answer != "ok" {
            eprintln!("mux_client_forward: forwarding request failed: Port forwarding failed");
            eprintln!("muxclient: master forward request failed");
            std::process::exit(255);
        }
        std::process::exit(0);
    }
    let listener = UnixListener::bind(socket).unwrap();
    // Never for ever: a test that fails must not leave it behind for long.
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_secs(120));
        std::process::exit(0);
    });
    for client in listener.incoming() {
        let mut client = client.unwrap();
        let mut line = String::new();
        BufReader::new(&client).read_line(&mut line).unwrap();
        // Waits for the test between Core's look at the port and the bind.
        while mode(&dir) == "slow" && !dir.join("go").exists() {
            std::thread::sleep(Duration::from_millis(20));
        }
        let port: u16 = line.trim().parse().unwrap();
        let Ok(forward) = TcpListener::bind(("127.0.0.1", port)) else {
            eprintln!("bind [127.0.0.1]:{port}: Address already in use");
            eprintln!("channel_setup_fwd_listener_tcpip: cannot listen to port: {port}");
            client.write_all(b"no").unwrap();
            continue;
        };
        let refuses = mode(&dir) == "refuse";
        std::thread::spawn(move || {
            for _connection in forward.incoming() {
                if refuses {
                    eprintln!("channel 1: open failed: connect failed: Connection refused");
                }
            }
        });
        client.write_all(b"ok").unwrap();
    }
}

fn mode(dir: &Path) -> String {
    let text = std::fs::read_to_string(dir.join("mode")).unwrap_or_default();
    text.trim().to_string()
}

/// Not a test: a Core of its own, so that it can be killed.
#[tokio::test]
async fn stand_in_core() {
    let Some(root) = std::env::var_os("STAND_IN_CORE").map(PathBuf::from) else {
        return;
    };
    let _core = start_core(&tunnel_config(&root)).await;
    tokio::time::sleep(Duration::from_secs(120)).await;
}

const SSH: &str = r#"#!/bin/sh
dir='@ROOT@'
case "$*" in *" bridge"|*" run --host "*) exec "$dir/linkssh" "$@" ;; esac
printf '%s\n' "$*" >> "$dir/argv"
case " $* " in
  *" -O forward "*) ;;
  *)
    echo $$ >> "$dir/pids"
    case "$(cat "$dir/mode" 2>/dev/null)" in
      die) cat "$dir/words" >&2; exit 255 ;;
      mute) exec sleep 60 ;;
    esac ;;
esac
STAND_IN_SSH="$*" STAND_IN_DIR="$dir" exec '@TESTS@' stand_in_ssh --exact --nocapture >/dev/null
"#;

fn tunnel_config(root: &Path) -> switchyard_core::config::CoreConfig {
    let mut cfg = config(root);
    cfg.ssh_binary = root.join("tunnelssh");
    cfg
}

struct Setup {
    rig: Rig,
    host: RemoteHost,
}

impl Drop for Setup {
    /// Only what the stand-ins of this test said they are.
    fn drop(&mut self) {
        for pid in pids(&self.rig.root) {
            if is_stand_in(pid) {
                // SAFETY: a plain signal to a process this test's Core started.
                unsafe { libc::kill(pid as i32, libc::SIGKILL) };
            }
        }
    }
}

async fn setup() -> Setup {
    setup_waiting(Duration::from_secs(20)).await
}

/// `wait`: how long a tunnel's port may take to answer.
async fn setup_waiting(wait: Duration) -> Setup {
    let mut host = None;
    let mut rig = rig_with(|c| {
        let root = c.home.parent().unwrap().to_path_buf();
        host = Some(RemoteHost::start(&root, "/usr/bin/false"));
        std::fs::rename(RemoteHost::ssh(&root), root.join("linkssh")).unwrap();
        let script = SSH.replace("@ROOT@", &root.display().to_string()).replace(
            "@TESTS@",
            &std::env::current_exe().unwrap().display().to_string(),
        );
        std::fs::write(root.join("tunnelssh"), script).unwrap();
        std::fs::set_permissions(
            root.join("tunnelssh"),
            std::fs::Permissions::from_mode(0o755),
        )
        .unwrap();
        c.ssh_binary = root.join("tunnelssh");
        c.tunnel_wait = wait;
    })
    .await;
    rig.add_host("box").await;
    Setup {
        rig,
        host: host.unwrap(),
    }
}

fn ssh_will_say(root: &Path, words: &str) {
    std::fs::write(root.join("words"), format!("{words}\n")).unwrap();
    std::fs::write(root.join("mode"), "die").unwrap();
}

const TIMED_OUT: &str =
    "Warning: something first\nssh: connect to host box port 22: Operation timed out";

fn kill_ssh(pid: u32) {
    // SAFETY: the stand-in that this test's Core started.
    unsafe { libc::kill(pid as i32, libc::SIGKILL) };
}

fn pids(root: &Path) -> Vec<u32> {
    let text = std::fs::read_to_string(root.join("pids")).unwrap_or_default();
    text.lines().map(|l| l.parse().unwrap()).collect()
}

fn there(pid: u32) -> bool {
    // SAFETY: signal 0 only asks whether the process is there.
    unsafe { libc::kill(pid as i32, 0) == 0 }
}

fn is_stand_in(pid: u32) -> bool {
    let out = Command::new("/bin/ps")
        .args(["-o", "command=", "-p", &pid.to_string()])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).contains("stand_in_ssh")
}

fn answers(port: u16) -> bool {
    TcpStream::connect(("127.0.0.1", port)).is_ok()
}

/// A port that was free a moment ago.
fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn port_of(tunnel: &Value) -> u16 {
    tunnel["local_port"].as_u64().unwrap() as u16
}

/// Opens a tunnel and gives its row.
async fn open(rig: &mut Rig, params: Value) -> Value {
    let tunnels = rig.ok("tunnels.open", params).await;
    tunnels["open"].as_array().unwrap().last().unwrap().clone()
}

async fn open_to(rig: &mut Rig, port: u16) -> Value {
    open(rig, json!({"host": "box", "target_port": port})).await
}

fn id(tunnel: &Value) -> String {
    tunnel["id"].as_str().unwrap().to_string()
}

async fn row(rig: &mut Rig, id: &str) -> Value {
    let tunnels = rig.ok("tunnels.list", json!({})).await;
    let rows = tunnels["open"].as_array().unwrap();
    rows.iter()
        .find(|t| t["id"] == id)
        .cloned()
        .unwrap_or_else(|| panic!("no tunnel {id}: {tunnels}"))
}

async fn until_state(rig: &mut Rig, id: &str, state: &str) -> Value {
    let until = Instant::now() + PATIENCE;
    loop {
        let row = row(rig, id).await;
        if row["state"] == state {
            return row;
        }
        assert!(Instant::now() < until, "never {state}: {row}");
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
}

fn arguments(root: &Path) -> Vec<String> {
    let text = std::fs::read_to_string(root.join("argv")).unwrap_or_default();
    text.lines().map(str::to_string).collect()
}

#[tokio::test]
async fn the_arguments_name_the_forward_and_never_clear_it() {
    let mut s = setup().await;
    let port = free_port();
    let tunnel = open(
        &mut s.rig,
        json!({"host": "box", "target_host": "db.internal", "target_port": port, "name": "orders db"}),
    )
    .await;
    assert_eq!(tunnel["state"], "connecting", "{tunnel}");
    assert_eq!(tunnel["name"], "orders db");
    until_state(&mut s.rig, &id(&tunnel), "open").await;
    let runs = arguments(&s.rig.root);
    let [master, forward] = &runs[..] else {
        panic!("a master, then its forward: {runs:?}");
    };
    let words: Vec<&str> = master.split(' ').collect();
    let socket = words[words.iter().position(|w| *w == "-S").unwrap() + 1];
    assert!(
        Path::new(socket).starts_with(s.rig.cfg.data_dir.join("ssh")),
        "{master}"
    );
    // The master carries nothing: nothing of the owner's configuration is opened.
    assert!(master.ends_with("-- u@box"), "{master}");
    assert!(!words.contains(&"-L"), "{master}");
    for option in [
        "-N",
        "-M",
        "BatchMode=yes",
        "StrictHostKeyChecking=yes",
        "ClearAllForwardings=yes",
        "ControlPersist=no",
        "LogLevel=INFO",
    ] {
        assert!(words.contains(&option), "{option}: {master}");
    }
    // The tunnel's port alone is added, by a client that reads no configuration.
    let expected =
        format!("-F none -S {socket} -O forward -L 127.0.0.1:{port}:db.internal:{port} x");
    assert_eq!(forward, &expected);
    assert_eq!(
        std::fs::metadata(socket).unwrap().permissions().mode() & 0o170000,
        0o140000
    );
    let folder = s.rig.cfg.data_dir.join("ssh");
    assert_eq!(
        std::fs::metadata(folder).unwrap().permissions().mode() & 0o777,
        0o700
    );

    // An address with colons is put in brackets.
    let other = open(
        &mut s.rig,
        json!({"host": "box", "target_host": "fe80::1", "target_port": free_port()}),
    )
    .await;
    until_state(&mut s.rig, &id(&other), "open").await;
    let runs = arguments(&s.rig.root);
    assert!(runs.iter().any(|a| a.contains(":[fe80::1]:")), "{runs:?}");
}

#[tokio::test]
async fn a_target_that_begins_with_a_dash_is_refused() {
    let mut s = setup().await;
    let long = "a".repeat(254);
    for target in ["-oProxyCommand=evil", "a b", "a;b", "", "$(id)", &long] {
        let (code, _) = s
            .rig
            .err(
                "tunnels.open",
                json!({"host": "box", "target_host": target, "target_port": 80}),
            )
            .await;
        assert_eq!(code, error_code::INVALID_PARAMS, "{target:?}");
    }
    for params in [
        json!({"host": "box", "target_port": 0}),
        json!({"host": "box", "target_port": 65536}),
        json!({"host": "box", "target_port": 80, "local_port": 0}),
    ] {
        let (code, _) = s.rig.err("tunnels.open", params.clone()).await;
        assert_eq!(code, error_code::INVALID_PARAMS, "{params}");
    }
    assert_eq!(arguments(&s.rig.root), Vec::<String>::new());
}

#[tokio::test]
async fn an_unknown_host_or_id_is_said_and_so_is_a_host_that_is_not_connected() {
    let mut s = setup().await;
    let (code, _) = s
        .rig
        .err("tunnels.open", json!({"host": "other", "target_port": 80}))
        .await;
    assert_eq!(code, error_code::NOT_FOUND);
    for method in ["tunnels.close", "tunnels.forget"] {
        let (code, _) = s.rig.err(method, json!({"id": "nope"})).await;
        assert_eq!(code, error_code::NOT_FOUND, "{method}");
    }
    s.host.stop_runner().await;
    s.rig.wait_host_down("box").await;
    let (code, message) = s
        .rig
        .err("tunnels.open", json!({"host": "box", "target_port": 80}))
        .await;
    assert_eq!(code, error_code::CONNECTOR_UNREACHABLE, "{message}");
}

#[tokio::test]
async fn the_same_local_port_is_taken_when_free_and_the_next_when_not() {
    let mut s = setup().await;
    let port = free_port();
    let first = open_to(&mut s.rig, port).await;
    assert_eq!(port_of(&first), port, "{first}");
    // Also while the first is only connecting and nothing listens yet.
    let params = json!({"host": "box", "target_host": "localhost", "target_port": port});
    let second = open(&mut s.rig, params).await;
    assert!(port_of(&second) > port, "{second}");
    until_state(&mut s.rig, &id(&first), "open").await;
    until_state(&mut s.rig, &id(&second), "open").await;
    // Taken by a server that listens on every address, where binding 127.0.0.1 still works.
    let server = TcpListener::bind("0.0.0.0:0").unwrap();
    let taken = server.local_addr().unwrap().port();
    let third = open_to(&mut s.rig, taken).await;
    assert_ne!(port_of(&third), taken, "{third}");
}

#[tokio::test]
async fn a_named_port_that_is_taken_is_a_conflict() {
    let mut s = setup().await;
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = server.local_addr().unwrap().port();
    let params = json!({"host": "box", "target_port": 80, "local_port": port});
    let answer = s.rig.client.call(1, "tunnels.open", params).await;
    assert_eq!(answer["error"]["code"], error_code::CONFLICT, "{answer}");
    assert_eq!(answer["error"]["data"], json!({"port": port}), "{answer}");
    let tunnels = s.rig.ok("tunnels.list", json!({})).await;
    assert_eq!(tunnels["open"], json!([]));
}

#[tokio::test]
async fn open_means_the_port_answers() {
    let mut s = setup().await;
    // ssh runs and listens nowhere; somebody else does on the port afterwards.
    std::fs::write(s.rig.root.join("mode"), "mute").unwrap();
    let port = free_port();
    let tunnel = open_to(&mut s.rig, port).await;
    let until = Instant::now() + PATIENCE;
    while pids(&s.rig.root).is_empty() {
        assert!(Instant::now() < until, "no ssh");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    // Between the look and the bind: the port is the tunnel's, and another program has it.
    let _stranger = TcpListener::bind(("127.0.0.1", port)).unwrap();
    tokio::time::sleep(Duration::from_secs(1)).await;
    let row_ = row(&mut s.rig, &id(&tunnel)).await;
    assert_eq!(row_["state"], "connecting", "{row_}");
    assert!(row_["since"].is_null(), "{row_}");

    std::fs::remove_file(s.rig.root.join("mode")).unwrap();
    let port = free_port();
    let tunnel = open_to(&mut s.rig, port).await;
    let row_ = until_state(&mut s.rig, &id(&tunnel), "open").await;
    assert!(answers(port), "open, and nothing answers");
    assert!(row_["since"].is_string(), "{row_}");
}

#[tokio::test]
async fn ssh_that_ends_is_tried_again_five_times_then_lost() {
    let mut s = setup().await;
    let port = free_port();
    let tunnel = open_to(&mut s.rig, port).await;
    until_state(&mut s.rig, &id(&tunnel), "open").await;
    let first = pids(&s.rig.root)[0];
    ssh_will_say(&s.rig.root, TIMED_OUT);
    kill_ssh(first);
    let lost = until_state(&mut s.rig, &id(&tunnel), "lost").await;
    assert_eq!(lost["tries"], 5, "{lost}");
    assert_eq!(
        lost["reason"], "ssh: connect to host box port 22: Operation timed out",
        "{lost}"
    );
    assert!(lost["since"].is_null(), "{lost}");
    assert_eq!(pids(&s.rig.root).len(), 6, "one, and five more");

    // "Open again" replaces the lost row.
    std::fs::remove_file(s.rig.root.join("mode")).unwrap();
    let again = open_to(&mut s.rig, port).await;
    until_state(&mut s.rig, &id(&again), "open").await;
    let tunnels = s.rig.ok("tunnels.list", json!({})).await;
    assert_eq!(tunnels["open"].as_array().unwrap().len(), 1, "{tunnels}");
    assert_eq!(tunnels["earlier"], json!([]), "{tunnels}");
}

#[tokio::test]
async fn a_tunnel_that_comes_back_is_open_again_on_the_same_port() {
    let mut s = setup().await;
    let port = free_port();
    let tunnel = open_to(&mut s.rig, port).await;
    until_state(&mut s.rig, &id(&tunnel), "open").await;
    let first = pids(&s.rig.root)[0];
    // SAFETY: the stand-in that this test's Core started.
    unsafe { libc::kill(first as i32, libc::SIGKILL) };
    let until = Instant::now() + PATIENCE;
    while pids(&s.rig.root).len() < 2 {
        assert!(Instant::now() < until, "not tried again");
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
    let row_ = until_state(&mut s.rig, &id(&tunnel), "open").await;
    assert_eq!(port_of(&row_), port);
    assert!(row_["tries"].is_null(), "{row_}");
}

#[tokio::test]
async fn close_ends_that_process_and_no_other() {
    let mut s = setup().await;
    let (a, b) = (free_port(), free_port());
    let first = open_to(&mut s.rig, a).await;
    until_state(&mut s.rig, &id(&first), "open").await;
    let second = open_to(&mut s.rig, b).await;
    until_state(&mut s.rig, &id(&second), "open").await;
    let [one, two] = pids(&s.rig.root)[..] else {
        panic!("two processes: {:?}", pids(&s.rig.root));
    };
    let tunnels = s.rig.ok("tunnels.close", json!({"id": id(&first)})).await;
    assert!(!there(one), "still running");
    assert!(!answers(a));
    assert!(there(two) && answers(b), "the other one was hit");
    assert_eq!(tunnels["open"].as_array().unwrap().len(), 1, "{tunnels}");
    assert_eq!(tunnels["earlier"][0]["id"], id(&first), "{tunnels}");
    assert_eq!(tunnels["earlier"][0]["state"], "closed", "{tunnels}");
    assert_eq!(tunnels["notes"].as_array().unwrap().len(), 1, "{tunnels}");
    // It does not come back.
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(pids(&s.rig.root).len(), 2);
}

#[tokio::test]
async fn a_host_that_is_removed_takes_its_tunnels_with_it() {
    let mut s = setup().await;
    let port = free_port();
    let tunnel = open_to(&mut s.rig, port).await;
    until_state(&mut s.rig, &id(&tunnel), "open").await;
    s.rig.ok("hosts.remove", json!({"name": "box"})).await;
    assert!(!there(pids(&s.rig.root)[0]));
    let tunnels = s.rig.ok("tunnels.list", json!({})).await;
    assert_eq!(tunnels["open"], json!([]), "{tunnels}");
}

/// A process of the test, ended and collected with it.
struct Own(Child);

impl Drop for Own {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[tokio::test]
async fn a_restart_of_core_ends_stale_tunnels_and_opens_none() {
    let mut s = setup().await;
    s.rig.stop_core().await;
    let core = Own(Command::new(std::env::current_exe().unwrap())
        .args(["stand_in_core", "--exact", "--nocapture"])
        .env("STAND_IN_CORE", &s.rig.root)
        .stdout(Stdio::null())
        .spawn()
        .unwrap());
    let until = Instant::now() + PATIENCE;
    while UnixStream::connect(&s.rig.cfg.socket_path).is_err() {
        assert!(Instant::now() < until, "no Core");
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
    s.rig.client = Client::connect(&s.rig.cfg.socket_path).await;
    s.rig.wait_host("box", "connected").await;
    let ports = [free_port(), free_port(), free_port()];
    for port in ports {
        let tunnel = open_to(&mut s.rig, port).await;
        until_state(&mut s.rig, &id(&tunnel), "open").await;
    }
    let stale = pids(&s.rig.root);
    assert_eq!(stale.len(), 3);
    drop(core); // SIGKILL: it ends nothing itself.
    assert!(stale.iter().all(|p| there(*p)), "nothing left to sweep");

    s.rig.start_core().await;
    let until = Instant::now() + PATIENCE;
    while stale.iter().any(|p| is_stand_in(*p)) {
        assert!(Instant::now() < until, "a stale tunnel is left");
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
    let tunnels = s.rig.ok("tunnels.list", json!({})).await;
    assert_eq!(tunnels["open"], json!([]), "{tunnels}");
    assert_eq!(tunnels["earlier"].as_array().unwrap().len(), 3, "{tunnels}");
    assert_eq!(pids(&s.rig.root).len(), 3, "one was opened by itself");
}

#[tokio::test]
async fn the_sweep_leaves_a_process_that_only_has_the_pid_of_a_tunnel() {
    let mut s = setup().await;
    s.rig.stop_core().await;
    let mut other = Own(Command::new("sleep").arg("60").spawn().unwrap());
    // As if a tunnel of an earlier Core had had this pid, long ago.
    let record = json!([{"pid": other.0.id(), "start": 1_000_000}]);
    std::fs::write(
        s.rig.cfg.data_dir.join("tunnel_procs.json"),
        record.to_string(),
    )
    .unwrap();
    s.rig.start_core().await;
    assert!(other.0.try_wait().unwrap().is_none(), "another was ended");
}

#[tokio::test]
async fn core_that_stops_leaves_no_tunnel() {
    let mut s = setup().await;
    let port = free_port();
    let tunnel = open_to(&mut s.rig, port).await;
    until_state(&mut s.rig, &id(&tunnel), "open").await;
    let pid = pids(&s.rig.root)[0];
    s.rig.stop_core().await;
    assert!(!there(pid), "it outlived Core");
    assert!(!answers(port));
    s.rig.start_core().await;
    let tunnels = s.rig.ok("tunnels.list", json!({})).await;
    assert_eq!(tunnels["open"], json!([]), "{tunnels}");
    assert_eq!(tunnels["earlier"][0]["local_port"], port, "{tunnels}");
}

#[tokio::test]
async fn earlier_keeps_twenty() {
    let mut s = setup().await;
    std::fs::write(s.rig.root.join("mode"), "mute").unwrap();
    for target in 1..=22u16 {
        let tunnel = open(
            &mut s.rig,
            json!({"host": "box", "target_port": 20000 + target, "name": "n"}),
        )
        .await;
        s.rig.ok("tunnels.close", json!({"id": id(&tunnel)})).await;
    }
    let tunnels = s.rig.ok("tunnels.list", json!({})).await;
    let earlier = tunnels["earlier"].as_array().unwrap();
    assert_eq!(earlier.len(), 20);
    assert_eq!(earlier[0]["target_port"], 20022, "the latest first");
    assert_eq!(earlier[19]["target_port"], 20003);

    // The same target again is one entry, not two.
    let tunnel = open_to(&mut s.rig, 20010).await;
    let tunnels = s.rig.ok("tunnels.close", json!({"id": id(&tunnel)})).await;
    assert_eq!(tunnels["earlier"].as_array().unwrap().len(), 20);
    assert_eq!(tunnels["earlier"][0]["target_port"], 20010);

    let forgotten = id(&tunnels["earlier"][0]);
    let tunnels = s.rig.ok("tunnels.forget", json!({"id": forgotten})).await;
    assert_eq!(tunnels["earlier"].as_array().unwrap().len(), 19);
    let kept = std::fs::read_to_string(s.rig.cfg.data_dir.join("tunnels.json")).unwrap();
    assert!(!kept.contains(&forgotten), "{kept}");
}

#[tokio::test]
async fn fifty_tunnels_are_the_most() {
    let mut s = setup().await;
    std::fs::write(s.rig.root.join("mode"), "mute").unwrap();
    for n in 0..50u16 {
        open_to(&mut s.rig, 21000 + n).await;
    }
    let (code, _) = s
        .rig
        .err("tunnels.open", json!({"host": "box", "target_port": 80}))
        .await;
    assert_eq!(code, error_code::CONFLICT);
}

/// Another program takes the tunnel's own port after Core looked, before `ssh` binds.
async fn taken_under_it(s: &mut Setup, params: Value) -> (Value, TcpListener) {
    std::fs::write(s.rig.root.join("mode"), "slow").unwrap();
    let port = params["local_port"]
        .as_u64()
        .or(params["target_port"].as_u64());
    let tunnel = open(&mut s.rig, params).await;
    let until = Instant::now() + PATIENCE;
    while pids(&s.rig.root).is_empty() {
        assert!(Instant::now() < until, "no ssh");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let stranger = TcpListener::bind(("127.0.0.1", port.unwrap() as u16)).unwrap();
    std::fs::write(s.rig.root.join("go"), "").unwrap();
    (tunnel, stranger)
}

#[tokio::test]
async fn a_port_core_chose_that_is_taken_under_it_gives_way_to_the_next() {
    let mut s = setup().await;
    let port = free_port();
    let params = json!({"host": "box", "target_port": port});
    let (tunnel, _stranger) = taken_under_it(&mut s, params).await;
    let row_ = until_state(&mut s.rig, &id(&tunnel), "open").await;
    assert_ne!(port_of(&row_), port, "{row_}");
    assert!(answers(port_of(&row_)));
    assert_eq!(pids(&s.rig.root).len(), 2);
    assert!(
        !there(pids(&s.rig.root)[0]),
        "the first ssh was left running"
    );
}

#[tokio::test]
async fn a_wished_port_that_is_taken_under_it_is_lost_with_the_words_of_ssh() {
    let mut s = setup().await;
    let port = free_port();
    let params = json!({"host": "box", "target_port": 80, "local_port": port});
    let (tunnel, _stranger) = taken_under_it(&mut s, params).await;
    let lost = until_state(&mut s.rig, &id(&tunnel), "lost").await;
    assert_eq!(port_of(&lost), port, "{lost}");
    let words = format!("bind [127.0.0.1]:{port}: Address already in use");
    assert_eq!(lost["reason"], words.as_str(), "{lost}");
    assert!(pids(&s.rig.root).iter().all(|p| !there(*p)));
}

#[tokio::test]
async fn a_port_that_never_answers_is_said_and_tried_again_then_lost() {
    let mut s = setup_waiting(Duration::from_millis(300)).await;
    std::fs::write(s.rig.root.join("mode"), "mute").unwrap();
    let tunnel = open_to(&mut s.rig, free_port()).await;
    let lost = until_state(&mut s.rig, &id(&tunnel), "lost").await;
    assert_eq!(lost["tries"], 5, "{lost}");
    assert_eq!(
        lost["reason"], "The local port did not answer in time.",
        "{lost}"
    );
    assert_eq!(pids(&s.rig.root).len(), 6);
    assert!(pids(&s.rig.root).iter().all(|p| !there(*p)));
}

#[tokio::test]
async fn the_same_target_again_is_the_row_that_is_there() {
    let mut s = setup().await;
    let port = free_port();
    let first = open_to(&mut s.rig, port).await;
    let params = json!({"host": "box", "target_port": port});
    // While it connects, and once it is open.
    for _ in 0..2 {
        let tunnels = s.rig.ok("tunnels.open", params.clone()).await;
        assert_eq!(tunnels["open"].as_array().unwrap().len(), 1, "{tunnels}");
        assert_eq!(tunnels["open"][0]["id"], id(&first), "{tunnels}");
        until_state(&mut s.rig, &id(&first), "open").await;
    }
    assert_eq!(pids(&s.rig.root).len(), 1);
    // Asking for the port it has is the same; another one is another tunnel.
    let mut named = params.clone();
    named["local_port"] = json!(port);
    let tunnels = s.rig.ok("tunnels.open", named.clone()).await;
    assert_eq!(tunnels["open"].as_array().unwrap().len(), 1, "{tunnels}");
    named["local_port"] = json!(free_port());
    let tunnels = s.rig.ok("tunnels.open", named).await;
    assert_eq!(tunnels["open"].as_array().unwrap().len(), 2, "{tunnels}");
}

/// A sleep of the computer, or an outage, of any length.
#[tokio::test]
async fn while_the_link_is_down_no_try_is_counted_and_the_tunnel_comes_back() {
    let mut s = setup().await;
    let tunnel = open_to(&mut s.rig, free_port()).await;
    until_state(&mut s.rig, &id(&tunnel), "open").await;
    s.host.stop_runner().await;
    s.rig.wait_host_down("box").await;
    kill_ssh(pids(&s.rig.root)[0]);
    // Longer than all the tries and their waits would take.
    tokio::time::sleep(Duration::from_secs(7)).await;
    let waiting = row(&mut s.rig, &id(&tunnel)).await;
    assert_eq!(waiting["state"], "reconnecting", "{waiting}");
    assert!(waiting["tries"].is_null(), "{waiting}");
    assert_eq!(pids(&s.rig.root).len(), 1, "tried with the link down");
    s.host.start_runner();
    until_state(&mut s.rig, &id(&tunnel), "open").await;
    assert_eq!(pids(&s.rig.root).len(), 2);
}

#[tokio::test]
async fn a_login_that_cannot_work_is_lost_at_once() {
    let mut s = setup().await;
    let cases = [
        "u@box: Permission denied (publickey,password).",
        "Host key verification failed.",
        "ssh: Could not resolve hostname box: nodename nor servname provided, or not known",
        "command-line: line 0: Bad configuration option: nonsense",
    ];
    for (n, words) in cases.iter().enumerate() {
        ssh_will_say(&s.rig.root, words);
        let tunnel = open_to(&mut s.rig, free_port()).await;
        let lost = until_state(&mut s.rig, &id(&tunnel), "lost").await;
        assert_eq!(lost["reason"], *words, "{lost}");
        assert!(lost["tries"].is_null(), "{lost}");
        // Every further try would count against this address at the server.
        tokio::time::sleep(Duration::from_millis(400)).await;
        assert_eq!(pids(&s.rig.root).len(), n + 1, "{words}");
    }
}

#[tokio::test]
async fn after_it_was_open_the_tries_wait_longer_each_time() {
    let mut s = setup().await;
    let tunnel = open_to(&mut s.rig, free_port()).await;
    until_state(&mut s.rig, &id(&tunnel), "open").await;
    ssh_will_say(&s.rig.root, "u@box: Permission denied (publickey).");
    let started = Instant::now();
    kill_ssh(pids(&s.rig.root)[0]);
    let lost = until_state(&mut s.rig, &id(&tunnel), "lost").await;
    assert_eq!(lost["tries"], 5, "{lost}");
    assert_eq!(pids(&s.rig.root).len(), 6);
    // 150 ms, then twice as long each time.
    let waited = started.elapsed();
    assert!(waited >= Duration::from_millis(150 * 31), "{waited:?}");
}

#[tokio::test]
async fn a_connection_the_far_end_refuses_is_said_on_the_open_row() {
    let mut s = setup().await;
    std::fs::write(s.rig.root.join("mode"), "refuse").unwrap();
    let port = free_port();
    let params = json!({"host": "box", "target_host": "db.internal", "target_port": port});
    let tunnel = open(&mut s.rig, params).await;
    let until = Instant::now() + PATIENCE;
    let row_ = loop {
        let row_ = row(&mut s.rig, &id(&tunnel)).await;
        if row_["state"] == "open" && row_["reason"].is_string() {
            break row_;
        }
        assert!(Instant::now() < until, "nothing said: {row_}");
        tokio::time::sleep(Duration::from_millis(30)).await;
    };
    let said = row_["reason"].as_str().unwrap();
    let start = format!("db.internal:{port} refused the connection at ");
    let time = said
        .strip_prefix(&start)
        .unwrap_or_else(|| panic!("{said}"));
    assert_eq!((time.len(), time.find(':')), (5, Some(2)), "{said}");
}

#[tokio::test]
async fn a_name_has_at_most_100_characters() {
    let mut s = setup().await;
    let params = json!({"host": "box", "target_port": 80, "name": "n".repeat(101)});
    let (code, _) = s.rig.err("tunnels.open", params).await;
    assert_eq!(code, error_code::INVALID_PARAMS);
    let params = json!({"host": "box", "target_port": 80, "name": "é".repeat(100)});
    s.rig.ok("tunnels.open", params).await;
}

#[tokio::test]
async fn a_note_of_processes_that_cannot_be_read_is_said() {
    let mut s = setup().await;
    s.rig.stop_core().await;
    std::fs::write(s.rig.cfg.data_dir.join("tunnel_procs.json"), "not json").unwrap();
    let folder = private_folder(&s.rig.cfg.data_dir.join("ssh"));
    drop(UnixListener::bind(folder.join("0badc0de")).unwrap());
    // Only sockets are Core's to remove there.
    std::fs::write(folder.join("notes.txt"), "kept").unwrap();
    s.rig.start_core().await;
    let tunnels = s.rig.ok("tunnels.list", json!({})).await;
    let notes = tunnels["notes"].to_string();
    assert!(notes.contains("may still run"), "{notes}");
    assert!(!folder.join("0badc0de").exists(), "an old socket is left");
    assert!(folder.join("notes.txt").exists(), "a file was removed");
}

fn private_folder(path: &Path) -> PathBuf {
    std::fs::create_dir_all(path).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700)).unwrap();
    path.to_path_buf()
}

#[tokio::test]
async fn a_link_at_the_socket_folder_is_not_followed() {
    let mut s = setup().await;
    s.rig.stop_core().await;
    // Somebody else's folder, with a socket and a file of theirs.
    let theirs = private_folder(&s.rig.root.join("theirs"));
    drop(UnixListener::bind(theirs.join("s.sock")).unwrap());
    std::fs::write(theirs.join("file"), "kept").unwrap();
    std::os::unix::fs::symlink(&theirs, s.rig.cfg.data_dir.join("ssh")).unwrap();
    s.rig.start_core().await;
    assert!(
        theirs.join("file").exists(),
        "the sweep went through the link"
    );
    assert!(
        theirs.join("s.sock").exists(),
        "the sweep went through the link"
    );
    s.rig.wait_host("box", "connected").await;
    let tunnel = open_to(&mut s.rig, free_port()).await;
    until_state(&mut s.rig, &id(&tunnel), "lost").await;
    assert_eq!(std::fs::read_dir(&theirs).unwrap().count(), 2);
}

#[tokio::test]
async fn a_socket_folder_others_can_enter_is_lost_at_once() {
    let mut s = setup().await;
    let folder = private_folder(&s.rig.cfg.data_dir.join("ssh"));
    std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(0o755)).unwrap();
    let tunnel = open_to(&mut s.rig, free_port()).await;
    let lost = until_state(&mut s.rig, &id(&tunnel), "lost").await;
    assert!(lost["tries"].is_null(), "{lost}");
    let why = lost["reason"].as_str().unwrap();
    assert!(why.starts_with("The folder for ssh's socket"), "{why}");
    assert_eq!(pids(&s.rig.root), Vec::<u32>::new());
}

#[tokio::test]
async fn an_open_tunnel_that_moves_to_another_port_says_so() {
    let mut s = setup().await;
    let port = free_port();
    let tunnel = open_to(&mut s.rig, port).await;
    until_state(&mut s.rig, &id(&tunnel), "open").await;
    std::fs::write(s.rig.root.join("mode"), "slow").unwrap();
    kill_ssh(pids(&s.rig.root)[0]);
    // Another program has the port before the new ssh asks for it.
    let until = Instant::now() + PATIENCE;
    let _stranger = loop {
        if let Ok(listener) = TcpListener::bind(("127.0.0.1", port)) {
            break listener;
        }
        assert!(Instant::now() < until, "the port is not free");
        tokio::time::sleep(Duration::from_millis(10)).await;
    };
    std::fs::write(s.rig.root.join("go"), "").unwrap();
    let until = Instant::now() + PATIENCE;
    let moved = loop {
        let row_ = row(&mut s.rig, &id(&tunnel)).await;
        if row_["state"] == "open" && port_of(&row_) != port {
            break row_;
        }
        assert!(Instant::now() < until, "not moved: {row_}");
        tokio::time::sleep(Duration::from_millis(30)).await;
    };
    assert_eq!(moved["reason"], format!("moved from {port}"), "{moved}");
}

#[tokio::test]
async fn a_change_is_told_at_most_once_a_second() {
    let mut s = setup().await;
    let mut listener = Client::connect(&s.rig.cfg.socket_path).await;
    listener.call(1, "events.subscribe", json!({})).await;
    let started = Instant::now();
    let tunnel = open_to(&mut s.rig, free_port()).await;
    until_state(&mut s.rig, &id(&tunnel), "open").await;
    s.rig.ok("tunnels.close", json!({"id": id(&tunnel)})).await;
    let mut told = 0;
    while let Ok(Some(line)) =
        tokio::time::timeout(Duration::from_secs(3), listener.recv_forever()).await
    {
        if line["params"]["type"] == "tunnels_changed" {
            told += 1;
        }
    }
    let seconds = started.elapsed().as_secs() - 3;
    assert!(told >= 1 && told <= seconds + 2, "{told} in {seconds} s");
}

#[tokio::test]
async fn core_announces_tunnels() {
    let mut s = setup().await;
    let pong = s.rig.ok("system.ping", json!({})).await;
    let capabilities = pong["capabilities"].as_array().unwrap();
    assert!(capabilities.contains(&json!("tunnels")), "{pong}");
}
