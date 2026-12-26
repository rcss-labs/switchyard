//! The helper on a private bus with a stand-in Core. Nothing here may reach the caller's
//! session bus, Core or app: every process starts with an empty environment whose bus
//! address, runtime folder, socket, PATH and app are all in a temporary folder.
//! Linux only, as the helper itself: a Mac has no session bus. Debug builds only: a release
//! build of the helper starts the installed app, whatever the test says.
#![cfg(all(target_os = "linux", debug_assertions))]

use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tempfile::TempDir;
use zbus::zvariant::OwnedValue;

const NAME: &str = "com.rcsslabs.switchyard.Launcher";
const KRUNNER: (&str, &str) = ("/krunner", "org.kde.krunner1");
const GNOME: (&str, &str) = ("/search", "org.gnome.Shell.SearchProvider2");

type Match = (
    String,
    String,
    String,
    i32,
    f64,
    HashMap<String, OwnedValue>,
);
type Meta = HashMap<String, OwnedValue>;

struct Bus {
    daemon: Child,
    address: String,
}

impl Bus {
    /// A bus of our own, with no service folders, so that nothing installed can be activated.
    fn start(dir: &Path) -> Bus {
        let socket = dir.join("bus");
        let config = dir.join("bus.conf");
        fs::write(
            &config,
            format!(
                "<busconfig><type>session</type><listen>unix:path={}</listen>\
                 <auth>EXTERNAL</auth><policy context=\"default\">\
                 <allow send_destination=\"*\" eavesdrop=\"true\"/>\
                 <allow eavesdrop=\"true\"/><allow own=\"*\"/></policy></busconfig>",
                socket.display()
            ),
        )
        .unwrap();
        let mut daemon = Command::new("dbus-daemon")
            .arg(format!("--config-file={}", config.display()))
            .args(["--nofork", "--print-address=1"])
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .stdout(Stdio::piped())
            .spawn()
            .expect("these tests need dbus-daemon on the PATH (package dbus)");
        let mut address = String::new();
        BufReader::new(daemon.stdout.take().unwrap())
            .read_line(&mut address)
            .unwrap();
        let address = address.trim().to_string();
        assert!(
            address.contains(socket.to_str().unwrap()),
            "not our bus: {address}"
        );
        Bus { daemon, address }
    }
}

impl Drop for Bus {
    fn drop(&mut self) {
        let _ = self.daemon.kill();
        let _ = self.daemon.wait();
    }
}

/// What the stand-in Core does with one request.
#[derive(Clone)]
enum Reply {
    Entries(Value),
    Late(Duration, Value),
    /// Answers and then ends the connection, as a Core that restarts does.
    Last(Value),
    Error(i64),
}

/// Words and limit of each request.
type Asked = Arc<Mutex<Vec<(String, u64)>>>;

/// A Core that answers `launcher.query` by the words asked.
fn fake_core(socket: &Path, answer: impl Fn(&str) -> Reply + Send + Sync + 'static) -> Asked {
    let listener = UnixListener::bind(socket).unwrap();
    let asked: Asked = Default::default();
    let seen = asked.clone();
    let answer = Arc::new(answer);
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let (seen, answer) = (seen.clone(), answer.clone());
            std::thread::spawn(move || serve(stream, &seen, &*answer));
        }
    });
    asked
}

fn serve(stream: UnixStream, seen: &Asked, answer: &dyn Fn(&str) -> Reply) {
    let mut writer = stream.try_clone().unwrap();
    for line in BufReader::new(stream).lines().map_while(Result::ok) {
        let request: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(request["method"], "launcher.query");
        let words = request["params"]["words"].as_str().unwrap().to_string();
        let limit = request["params"]["limit"].as_u64().unwrap();
        seen.lock().unwrap().push((words.clone(), limit));
        let mut last = false;
        let outcome = match answer(&words) {
            Reply::Entries(entries) => Ok(entries),
            Reply::Late(wait, entries) => {
                std::thread::sleep(wait);
                Ok(entries)
            }
            Reply::Last(entries) => {
                last = true;
                Ok(entries)
            }
            Reply::Error(code) => Err(code),
        };
        let response = match outcome {
            Ok(entries) => {
                json!({"jsonrpc": "2.0", "id": request["id"], "result": {"entries": entries}})
            }
            Err(code) => json!({"jsonrpc": "2.0", "id": request["id"],
                "error": {"code": code, "message": "no"}}),
        };
        if writer
            .write_all(format!("{response}\n").as_bytes())
            .is_err()
            || last
        {
            return;
        }
    }
}

fn entry(kind: &str, id: Option<&str>, title: &str, note: &str, waiting: bool) -> Value {
    json!({"kind": kind, "id": id, "title": title, "note": note, "waiting": waiting})
}

fn some_entries() -> Value {
    json!([
        entry("agent", Some("a1"), "login-fix", "asks · infra", true),
        entry("agent", Some("b2"), "docs", "running · webshop", false),
        entry("questions", None, "Questions", "1 agent waits", false),
        entry("item", Some("github:acme/shop#1"), "Cart", "GitHub", false),
        entry("open", None, "Open Switchyard", "", false),
    ])
}

fn new_line(words: &str) -> Value {
    let rest = words.split_once(' ').map(|x| x.1).unwrap_or_default();
    let short: String = rest.chars().take(20).collect();
    json!([entry(
        "new",
        None,
        &format!("New agent: {short}"),
        "",
        false
    )])
}

struct World {
    bus: Bus,
    dir: TempDir,
}

impl World {
    fn new() -> World {
        let dir = tempfile::tempdir().unwrap();
        let bus = Bus::start(dir.path());
        World { bus, dir }
    }

    fn socket(&self) -> PathBuf {
        self.dir.path().join("core.sock")
    }

    fn core(&self, answer: impl Fn(&str) -> Reply + Send + Sync + 'static) -> Asked {
        fake_core(&self.socket(), answer)
    }

    fn answering(&self) -> Asked {
        self.core(|_| Reply::Entries(some_entries()))
    }

    fn command(&self, extra: &[(&str, &str)]) -> Command {
        let dir = self.dir.path();
        let app = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/fake-switchyard.sh"
        );
        let mut command = Command::new(env!("CARGO_BIN_EXE_switchyard-launcher"));
        command
            .env_clear()
            .env("DBUS_SESSION_BUS_ADDRESS", &self.bus.address)
            .env("XDG_RUNTIME_DIR", dir)
            .env("HOME", dir)
            .env("PATH", dir)
            .env("SWITCHYARD_SOCKET", self.socket())
            .env("SWITCHYARD_LAUNCHER_APP", app)
            .env("FAKE_SWITCHYARD_OUT", self.out())
            .envs(extra.iter().copied())
            .stdin(Stdio::null());
        command
    }

    fn out(&self) -> PathBuf {
        self.dir.path().join("started")
    }

    async fn client(&self) -> zbus::Connection {
        zbus::connection::Builder::address(self.bus.address.as_str())
            .unwrap()
            .build()
            .await
            .unwrap()
    }

    async fn helper(&self, extra: &[(&str, &str)]) -> Helper {
        let stderr = self.dir.path().join("stderr");
        let mut child = self
            .command(extra)
            .stderr(fs::File::create(&stderr).unwrap())
            .spawn()
            .unwrap();
        let client = self.client().await;
        let bus = zbus::fdo::DBusProxy::new(&client).await.unwrap();
        let start = Instant::now();
        while !bus.name_has_owner(NAME.try_into().unwrap()).await.unwrap() {
            let ended = child.try_wait().unwrap();
            if ended.is_some() || start.elapsed() > Duration::from_secs(5) {
                let _ = child.kill();
                let _ = child.wait();
                panic!("the helper did not take its name ({ended:?})");
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        Helper {
            child,
            client,
            stderr,
        }
    }

    /// What the stand-in app was started with.
    async fn started(&self) -> HashMap<String, String> {
        let start = Instant::now();
        loop {
            if let Ok(text) = fs::read_to_string(self.out()) {
                let _ = fs::remove_file(self.out());
                return text
                    .lines()
                    .filter_map(|l| l.split_once('='))
                    .map(|(k, v)| (k.to_string(), v.to_string()))
                    .collect();
            }
            assert!(
                start.elapsed() < Duration::from_secs(5),
                "the app was not started"
            );
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    async fn nothing_started(&self) {
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(!self.out().exists(), "the app was started");
    }
}

struct Helper {
    child: Child,
    client: zbus::Connection,
    stderr: PathBuf,
}

impl Drop for Helper {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Helper {
    async fn call<B>(&self, to: (&str, &str), method: &str, body: &B) -> zbus::Message
    where
        B: zbus::export::serde::Serialize + zbus::zvariant::DynamicType,
    {
        self.client
            .call_method(Some(NAME), to.0, Some(to.1), method, body)
            .await
            .unwrap_or_else(|e| panic!("{method}: {e}"))
    }

    async fn matches(&self, query: &str) -> Vec<Match> {
        let reply = self.call(KRUNNER, "Match", &(query,)).await;
        reply.body().deserialize().unwrap()
    }

    async fn run(&self, id: &str) {
        self.call(KRUNNER, "Run", &(id, "")).await;
    }

    async fn search(&self, terms: &[&str]) -> Vec<String> {
        let reply = self.call(GNOME, "GetInitialResultSet", &(terms,)).await;
        reply.body().deserialize().unwrap()
    }

    async fn activate(&self, id: &str, terms: &[&str]) {
        self.call(GNOME, "ActivateResult", &(id, terms, 0u32)).await;
    }

    async fn ended(&mut self, within: Duration) -> Option<std::process::ExitStatus> {
        let start = Instant::now();
        while start.elapsed() < within {
            if let Some(status) = self.child.try_wait().unwrap() {
                return Some(status);
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        None
    }

    fn stderr(&self) -> String {
        fs::read_to_string(&self.stderr).unwrap()
    }
}

fn text(meta: &Meta, key: &str) -> String {
    String::try_from(meta[key].try_clone().unwrap()).unwrap()
}

/// The D-Bus types of a method's arguments of one direction in the copied XML.
fn xml_types(method: &str, direction: &str) -> String {
    let xml = include_str!("fixtures/kf6_org.kde.krunner1.xml");
    let body = xml
        .split(&format!("<method name=\"{method}\">"))
        .nth(1)
        .unwrap()
        .split("</method>")
        .next()
        .unwrap();
    body.split("<arg ")
        .skip(1)
        .map(|arg| arg.split('>').next().unwrap())
        .filter(|arg| arg.contains(&format!("direction=\"{direction}\"")))
        .map(|arg| {
            arg.split("type=\"")
                .nth(1)
                .unwrap()
                .split('"')
                .next()
                .unwrap()
        })
        .collect()
}

#[tokio::test]
async fn krunner_gets_its_lines_in_its_types() {
    let world = World::new();
    let asked = world.answering();
    let helper = world.helper(&[]).await;

    let reply = helper.call(KRUNNER, "Match", &("login",)).await;
    assert_eq!(
        reply.body().signature().to_string(),
        xml_types("Match", "out")
    );
    let lines: Vec<Match> = reply.body().deserialize().unwrap();
    let ids: Vec<&str> = lines.iter().map(|l| l.0.as_str()).collect();
    assert_eq!(
        ids,
        [
            "ask:a1",
            "agent:b2",
            "questions",
            "item:github:acme/shop#1",
            "show"
        ]
    );
    assert_eq!(lines[0].1, "login-fix");
    assert_eq!(lines[0].2, "com.rcsslabs.switchyard");
    assert_eq!(lines[0].3, 50, "moderate without the trigger");
    assert_eq!(lines[0].4, 1.0);
    assert!(lines.windows(2).all(|w| w[0].4 > w[1].4 && w[1].4 > 0.0));
    let subtext = lines[0].5["subtext"].try_clone().unwrap();
    assert_eq!(String::try_from(subtext).unwrap(), "asks · infra");
    assert_eq!(asked.lock().unwrap()[0], ("login".to_string(), 6));

    let actions = helper.call(KRUNNER, "Actions", &()).await;
    assert_eq!(
        actions.body().signature().to_string(),
        xml_types("Actions", "out")
    );
    let actions: Vec<(String, String, String)> = actions.body().deserialize().unwrap();
    assert!(actions.is_empty());

    helper.call(KRUNNER, "Teardown", &()).await;
    for query in ["yard login", "Agent login"] {
        let lines = helper.matches(query).await;
        assert!(lines.iter().all(|l| l.3 == 70), "high after the trigger");
    }

    let long = "é".repeat(300);
    helper.matches(&long).await;
    assert_eq!(asked.lock().unwrap().last().unwrap().0, "é".repeat(200));
}

#[tokio::test]
async fn gnome_gets_ids_and_metas_in_its_types() {
    let world = World::new();
    let asked = world.answering();
    let helper = world.helper(&[]).await;

    let reply = helper
        .call(GNOME, "GetInitialResultSet", &(&["log", "fix"][..],))
        .await;
    assert_eq!(reply.body().signature().to_string(), "as");
    let ids: Vec<String> = reply.body().deserialize().unwrap();
    assert_eq!(asked.lock().unwrap()[0], ("log fix".to_string(), 3));

    let reply = helper
        .call(
            GNOME,
            "GetSubsearchResultSet",
            &(&["gone"][..], &["login"][..]),
        )
        .await;
    let again: Vec<String> = reply.body().deserialize().unwrap();
    assert_eq!(again, ids, "the former results are not trusted");
    assert_eq!(asked.lock().unwrap()[1].0, "login");

    let reply = helper
        .call(GNOME, "GetResultMetas", &(&["ask:a1", "no-such-id"][..],))
        .await;
    assert_eq!(reply.body().signature().to_string(), "aa{sv}");
    let metas: Vec<Meta> = reply.body().deserialize().unwrap();
    assert_eq!(metas.len(), 2, "GNOME throws when the count differs");
    assert_eq!(text(&metas[1], "id"), "no-such-id");
    assert_eq!(text(&metas[0], "id"), "ask:a1");
    assert_eq!(text(&metas[0], "name"), "login-fix");
    assert_eq!(text(&metas[0], "description"), "asks · infra");
    assert_eq!(text(&metas[0], "gicon"), "com.rcsslabs.switchyard");
}

#[tokio::test]
async fn gnome_shows_at_most_three() {
    let world = World::new();
    world.answering();
    let helper = world.helper(&[]).await;
    assert_eq!(
        helper.search(&["login"]).await,
        ["ask:a1", "agent:b2", "questions"]
    );
}

#[tokio::test]
async fn return_starts_the_app_with_the_place() {
    let world = World::new();
    world.answering();
    let stale = [
        ("SWITCHYARD_OPEN", "stale"),
        ("SWITCHYARD_OPEN_TEXT", "stale"),
        ("XDG_ACTIVATION_TOKEN", "stale"),
        ("DBUS_STARTER_ADDRESS", "stale"),
        ("DBUS_STARTER_BUS_TYPE", "stale"),
        ("INVOCATION_ID", "stale"),
        ("JOURNAL_STREAM", "stale"),
        ("SWITCHYARD_LAUNCHER_IDLE_MS", "60000"),
        ("WAYLAND_DISPLAY", "wayland-test"),
    ];
    let helper = world.helper(&stale).await;

    helper.matches("login").await;
    helper.run("ask:a1").await;
    let app = world.started().await;
    assert_eq!(app["#args"], "0");
    assert_eq!(app["SWITCHYARD_OPEN"], "ask:a1");
    assert!(!app.contains_key("SWITCHYARD_OPEN_TEXT"));
    assert!(!app.contains_key("XDG_ACTIVATION_TOKEN"));
    for name in [
        "DBUS_STARTER_ADDRESS",
        "DBUS_STARTER_BUS_TYPE",
        "INVOCATION_ID",
    ] {
        assert!(!app.contains_key(name), "{name}");
    }
    assert!(!app.contains_key("JOURNAL_STREAM"));
    assert!(!app.keys().any(|k| k.starts_with("SWITCHYARD_LAUNCHER_")));
    assert_eq!(app["WAYLAND_DISPLAY"], "wayland-test");

    helper.activate("agent:b2", &["docs"]).await;
    assert_eq!(world.started().await["SWITCHYARD_OPEN"], "agent:b2");

    helper
        .call(GNOME, "LaunchSearch", &(&["docs"][..], 0u32))
        .await;
    let app = world.started().await;
    assert_eq!(app["SWITCHYARD_OPEN"], "show");
    assert!(!app.contains_key("SWITCHYARD_OPEN_TEXT"));
}

#[tokio::test]
async fn new_agent_from_krunner_carries_the_last_offered_text() {
    let world = World::new();
    world.core(|words| Reply::Entries(new_line(words)));
    let helper = world.helper(&[]).await;

    helper.matches("agent first").await;
    let long = "fix the login page\tof the web shop, ".repeat(8);
    helper.matches(&format!("Agent {long}")).await;
    helper.run("new").await;
    let app = world.started().await;
    assert_eq!(app["#args"], "0");
    assert_eq!(app["SWITCHYARD_OPEN"], "new");
    // longer than both the shortened title and what Core was asked
    assert!(long.chars().count() > 200);
    assert_eq!(
        app["SWITCHYARD_OPEN_TEXT"],
        switchyard_proto::clean_text(&long)
    );
}

#[tokio::test]
async fn new_agent_from_gnome_carries_the_words() {
    let world = World::new();
    let helper = world.helper(&[]).await;
    helper
        .activate("new", &["yard", "fix", "the\u{2028}login"])
        .await;
    let app = world.started().await;
    assert_eq!(app["SWITCHYARD_OPEN"], "new");
    assert_eq!(app["SWITCHYARD_OPEN_TEXT"], "fix the login");
}

#[tokio::test]
async fn an_id_that_is_no_place_starts_nothing() {
    let world = World::new();
    let helper = world.helper(&[]).await;
    for id in ["", "agent:a/b", "agent:", "delete:a1", "show --help", "New"] {
        helper.run(id).await;
        helper.activate(id, &["x"]).await;
    }
    world.nothing_started().await;
}

#[tokio::test]
async fn the_activation_token_is_passed_on() {
    let world = World::new();
    let helper = world.helper(&[]).await;

    helper
        .call(KRUNNER, "SetActivationToken", &("kwin-42",))
        .await;
    helper.run("questions").await;
    assert_eq!(world.started().await["XDG_ACTIVATION_TOKEN"], "kwin-42");

    // a token is for one Run
    helper.run("questions").await;
    assert!(!world.started().await.contains_key("XDG_ACTIVATION_TOKEN"));
}

#[tokio::test]
async fn a_slow_core_gives_nothing_within_half_a_second() {
    let world = World::new();
    world.core(|_| Reply::Late(Duration::from_secs(2), some_entries()));
    let helper = world.helper(&[]).await;
    for _ in 0..2 {
        let start = Instant::now();
        assert!(helper.matches("yard login").await.is_empty());
        assert!(start.elapsed() < Duration::from_millis(500));
    }
}

#[tokio::test]
async fn a_late_answer_is_not_taken_for_the_next_question() {
    let world = World::new();
    world.core(|words| {
        let line = json!([entry("agent", Some(words), words, "", false)]);
        if words == "slow" {
            Reply::Late(Duration::from_millis(450), line)
        } else {
            Reply::Entries(line)
        }
    });
    let helper = world.helper(&[]).await;
    assert!(helper.matches("slow").await.is_empty());
    assert_eq!(helper.matches("next").await[0].0, "agent:next");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(helper.matches("third").await[0].0, "agent:third");
}

#[tokio::test]
async fn a_stopped_core_is_said_after_yard_and_found_again() {
    let world = World::new();
    let helper = world.helper(&[]).await;
    assert!(helper.matches("login").await.is_empty());
    let lines = helper.matches("yard").await;
    assert_eq!(lines[0].1, "Switchyard Core is not running");
    assert_eq!(lines[0].0, "show");

    world.answering();
    assert_eq!(helper.matches("login").await[0].0, "ask:a1");
}

#[tokio::test]
async fn nothing_typed_is_written_to_stderr() {
    let world = World::new();
    // answers with something that is no list of entries, so that there is an error to tell
    world.core(|_| Reply::Entries(json!("SECRETTITLE")));
    let helper = world
        .helper(&[("SWITCHYARD_LAUNCHER_APP", "/nonexistent")])
        .await;
    helper.matches("agent SECRETWORD").await;
    helper.search(&["agent", "SECRETWORD"]).await;
    helper.run("agent:SECRETWORD/").await;
    helper.activate("new", &["agent", "SECRETWORD"]).await;
    let stderr = helper.stderr();
    assert!(
        stderr.contains("could not be started"),
        "errors are told: {stderr:?}"
    );
    assert!(!stderr.contains("SECRET"), "{stderr}");
}

#[tokio::test]
async fn it_ends_when_idle() {
    let world = World::new();
    let mut helper = world
        .helper(&[("SWITCHYARD_LAUNCHER_IDLE_MS", "300")])
        .await;
    let status = helper.ended(Duration::from_secs(5)).await;
    assert!(status.expect("still running").success());
}

#[tokio::test]
async fn a_second_helper_ends_at_once() {
    let world = World::new();
    let _first = world.helper(&[]).await;
    let mut second = world.command(&[]).spawn().unwrap();
    let start = Instant::now();
    let status = loop {
        if let Some(status) = second.try_wait().unwrap() {
            break status;
        }
        if start.elapsed() > Duration::from_secs(5) {
            let _ = second.kill();
            panic!("the second helper stayed");
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    };
    assert!(status.success());
}

/// State and parent of a process, from `/proc/PID/stat`.
fn process(pid: u32) -> Option<(char, u32)> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let mut fields = stat.rsplit_once(')')?.1.split_whitespace();
    let state = fields.next()?.chars().next()?;
    Some((state, fields.next()?.parse().ok()?))
}

#[tokio::test]
async fn the_started_app_is_reaped_and_outlives_the_helper() {
    let world = World::new();
    let mut helper = world
        .helper(&[("SWITCHYARD_LAUNCHER_IDLE_MS", "1500")])
        .await;
    let helper_pid = helper.child.id();

    helper.run("show").await;
    let short: u32 = world.started().await["#pid"].parse().unwrap();
    let start = Instant::now();
    while process(short).is_some_and(|(_, parent)| parent == helper_pid) {
        assert!(start.elapsed() < Duration::from_secs(1), "left a zombie");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }

    // a second helper's environment cannot be changed, so a new one for the app that stays
    helper.child.kill().unwrap();
    helper.child.wait().unwrap();
    let _systemd = world.systemd(DONE).await;
    let mut helper = world
        .helper(&[
            ("SWITCHYARD_LAUNCHER_IDLE_MS", "300"),
            ("FAKE_SWITCHYARD_STAY", "20"),
        ])
        .await;
    helper.run("show").await;
    let app: u32 = world.started().await["#pid"].parse().unwrap();
    let ended = helper.ended(Duration::from_secs(5)).await;
    let alive = process(app).is_some_and(|(state, _)| state != 'Z');
    let _ = Command::new("/bin/kill").arg(app.to_string()).status();
    assert!(ended.is_some(), "the helper waits for the app");
    assert!(alive, "the app ended with the helper");
}

/// The helper cannot act: the only method of Core in its code is the query.
#[test]
fn the_helper_knows_two_methods_of_core() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut seen = 0;
    for file in fs::read_dir(src).unwrap() {
        let code = fs::read_to_string(file.unwrap().path()).unwrap();
        seen += code.matches("METHOD_LAUNCHER_QUERY").count();
        assert!(!code.contains("method::"), "a method of proto's table");
        for (at, _) in code.match_indices("METHOD_") {
            // the second is the error code an older Core answers with
            let known = ["METHOD_LAUNCHER_QUERY", "METHOD_NOT_FOUND"];
            assert!(known.iter().any(|k| code[at..].starts_with(k)));
        }
        for literal in code.split('"').skip(1).step_by(2) {
            let parts: Vec<&str> = literal.split('.').collect();
            let word =
                |p: &&str| !p.is_empty() && p.bytes().all(|b| b.is_ascii_lowercase() || b == b'_');
            if parts.len() == 2 && parts.iter().all(word) {
                assert!(
                    ["launcher.query", "system.ping"].contains(&literal),
                    "{literal}"
                );
            }
        }
    }
    assert!(seen > 0, "the query is asked somewhere");
}

/// What Plasma does on Wayland: it hides its window, which ends the session, then gets the
/// token and only then runs.
#[tokio::test]
async fn a_run_after_teardown_brings_the_text_and_the_token() {
    let world = World::new();
    world.core(|words| Reply::Entries(new_line(words)));
    let helper = world.helper(&[]).await;

    helper.matches("agent fix it").await;
    helper.call(KRUNNER, "Teardown", &()).await;
    helper
        .call(KRUNNER, "SetActivationToken", &("kwin-7",))
        .await;
    helper.run("new").await;
    let app = world.started().await;
    assert_eq!(app["SWITCHYARD_OPEN_TEXT"], "fix it");
    assert_eq!(app["XDG_ACTIVATION_TOKEN"], "kwin-7");

    helper.run("new").await;
    assert!(!world.started().await.contains_key("SWITCHYARD_OPEN_TEXT"));
}

#[tokio::test]
async fn the_text_is_forgotten_a_while_after_teardown() {
    let world = World::new();
    world.core(|words| Reply::Entries(new_line(words)));
    let helper = world
        .helper(&[("SWITCHYARD_LAUNCHER_FORGET_MS", "200")])
        .await;

    helper.matches("agent fix it").await;
    helper.call(KRUNNER, "Teardown", &()).await;
    tokio::time::sleep(Duration::from_millis(400)).await;
    helper.run("new").await;
    let app = world.started().await;
    assert_eq!(app["SWITCHYARD_OPEN"], "new");
    assert!(!app.contains_key("SWITCHYARD_OPEN_TEXT"));

    // a new offer replaces the one that was to be forgotten
    helper.matches("agent one").await;
    helper.call(KRUNNER, "Teardown", &()).await;
    helper.matches("agent two").await;
    tokio::time::sleep(Duration::from_millis(400)).await;
    helper.run("new").await;
    assert_eq!(world.started().await["SWITCHYARD_OPEN_TEXT"], "two");
}

#[tokio::test]
async fn a_match_that_ends_after_teardown_keeps_nothing() {
    let world = World::new();
    world.core(|words| Reply::Late(Duration::from_millis(200), new_line(words)));
    let helper = world.helper(&[]).await;

    let (lines, _) = tokio::join!(helper.matches("agent late"), async {
        tokio::time::sleep(Duration::from_millis(50)).await;
        helper.call(KRUNNER, "Teardown", &()).await
    });
    assert_eq!(lines.len(), 1);
    helper.run("new").await;
    assert!(!world.started().await.contains_key("SWITCHYARD_OPEN_TEXT"));
}

#[tokio::test]
async fn overlapping_matches_keep_the_newest_text() {
    let world = World::new();
    world.core(|words| {
        if words.ends_with("older") {
            Reply::Late(Duration::from_millis(150), new_line(words))
        } else {
            Reply::Entries(new_line(words))
        }
    });
    let helper = world.helper(&[]).await;

    let (older, newer) = tokio::join!(helper.matches("agent older"), async {
        tokio::time::sleep(Duration::from_millis(30)).await;
        helper.matches("agent newer").await
    });
    assert_eq!((older.len(), newer.len()), (1, 1));
    helper.run("new").await;
    assert_eq!(world.started().await["SWITCHYARD_OPEN_TEXT"], "newer");
}

#[tokio::test]
async fn the_helper_stays_while_it_keeps_a_text() {
    let world = World::new();
    world.core(|words| Reply::Entries(new_line(words)));
    let mut helper = world
        .helper(&[("SWITCHYARD_LAUNCHER_IDLE_MS", "400")])
        .await;

    helper.matches("agent after a pause").await;
    assert!(helper.ended(Duration::from_millis(1200)).await.is_none());
    helper.run("new").await;
    assert_eq!(
        world.started().await["SWITCHYARD_OPEN_TEXT"],
        "after a pause"
    );
    // nothing is kept any more
    assert!(helper.ended(Duration::from_secs(5)).await.is_some());
}

#[tokio::test]
async fn a_kept_text_holds_the_helper_only_so_long() {
    let world = World::new();
    world.core(|words| Reply::Entries(new_line(words)));
    let mut helper = world
        .helper(&[
            ("SWITCHYARD_LAUNCHER_IDLE_MS", "400"),
            ("SWITCHYARD_LAUNCHER_KEEP_MS", "1500"),
        ])
        .await;

    let offered = Instant::now();
    helper.matches("agent never run").await;
    assert!(helper.ended(Duration::from_secs(5)).await.is_some());
    assert!(offered.elapsed() >= Duration::from_millis(1400));
}

#[tokio::test]
async fn calls_on_the_bus_keep_the_helper() {
    let world = World::new();
    let mut helper = world
        .helper(&[("SWITCHYARD_LAUNCHER_IDLE_MS", "600")])
        .await;
    for _ in 0..10 {
        helper.call(KRUNNER, "Actions", &()).await;
        assert!(helper.ended(Duration::from_millis(150)).await.is_none());
    }
    assert!(helper.ended(Duration::from_secs(5)).await.is_some());
}

#[tokio::test]
async fn gnome_caches_metas_so_the_new_line_reads_the_same_for_every_text() {
    let world = World::new();
    world.core(|words| Reply::Entries(new_line(words)));
    let helper = world.helper(&[]).await;
    for (terms, description) in [
        (&["agent", "fix"][..], "Opens the form with these words"),
        (&["agent", "other"][..], "Opens the form with these words"),
        (&["agent"][..], ""),
    ] {
        let ids = helper.search(terms).await;
        assert_eq!(ids, ["new"]);
        let reply = helper.call(GNOME, "GetResultMetas", &(&ids,)).await;
        let metas: Vec<Meta> = reply.body().deserialize().unwrap();
        assert_eq!(text(&metas[0], "name"), "New agent");
        assert_eq!(text(&metas[0], "description"), description);
    }
}

#[tokio::test]
async fn gnome_may_ask_for_the_metas_of_the_answer_before() {
    let world = World::new();
    world.core(|words| Reply::Entries(json!([entry("agent", Some(words), words, "idle", false)])));
    let helper = world.helper(&[]).await;
    let first = helper.search(&["first"]).await;
    let second = helper.search(&["second"]).await;
    let asked = [first[0].as_str(), second[0].as_str()];
    let reply = helper.call(GNOME, "GetResultMetas", &(&asked[..],)).await;
    let metas: Vec<Meta> = reply.body().deserialize().unwrap();
    assert_eq!(text(&metas[0], "name"), "first");
    assert_eq!(text(&metas[1], "name"), "second");
}

#[tokio::test]
async fn an_older_core_on_the_wire_offers_only_open() {
    let world = World::new();
    world.core(|_| Reply::Error(-32601));
    let helper = world.helper(&[]).await;
    assert!(helper.matches("login").await.is_empty());
    let lines = helper.matches("yard login").await;
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0].1, "Open Switchyard");
    assert_eq!(helper.stderr(), "");
}

#[tokio::test]
async fn a_core_restarted_behind_a_held_connection_is_found_again() {
    let world = World::new();
    let asked = world.core(|_| Reply::Last(some_entries()));
    let helper = world.helper(&[]).await;
    for _ in 0..3 {
        assert_eq!(helper.matches("login").await.len(), 5);
    }
    assert_eq!(asked.lock().unwrap().len(), 3);
}

/// What the stand-in for systemd does with a request for a scope.
#[derive(Clone, Copy)]
enum Scope {
    Refused,
    NoAnswer,
    /// The job is queued, and ends so after that long.
    Job(&'static str, Duration),
}

/// Stands in for systemd's user manager on the private bus.
struct Systemd {
    calls: Arc<Mutex<Vec<Unit>>>,
    scope: Scope,
    subscribed: bool,
}

struct Unit {
    name: String,
    mode: String,
    properties: HashMap<String, OwnedValue>,
}

fn job(number: u32) -> zbus::zvariant::OwnedObjectPath {
    zbus::zvariant::ObjectPath::try_from(format!("/org/freedesktop/systemd1/job/{number}"))
        .unwrap()
        .into()
}

#[zbus::interface(name = "org.freedesktop.systemd1.Manager")]
impl Systemd {
    fn subscribe(&mut self) {
        self.subscribed = true;
    }

    async fn start_transient_unit(
        &self,
        name: String,
        mode: String,
        properties: Vec<(String, OwnedValue)>,
        _aux: Vec<(String, Vec<(String, OwnedValue)>)>,
        #[zbus(signal_emitter)] emitter: zbus::object_server::SignalEmitter<'_>,
    ) -> zbus::fdo::Result<zbus::zvariant::OwnedObjectPath> {
        self.calls.lock().unwrap().push(Unit {
            name: name.clone(),
            mode,
            properties: properties.into_iter().collect(),
        });
        match self.scope {
            Scope::Refused => return Err(zbus::fdo::Error::AccessDenied("no".into())),
            Scope::NoAnswer => std::future::pending::<()>().await,
            // systemd sends job signals only to those who subscribed
            Scope::Job(result, after) if self.subscribed => {
                let emitter = emitter.to_owned();
                let end = async move {
                    tokio::time::sleep(after).await;
                    // another one's job, which says nothing about ours
                    Systemd::job_removed(&emitter, 8, job(8), "other.scope", "done")
                        .await
                        .unwrap();
                    Systemd::job_removed(&emitter, 7, job(7), &name, result)
                        .await
                        .unwrap();
                };
                if after.is_zero() {
                    // before the reply, as a quick systemd may
                    end.await;
                } else {
                    tokio::spawn(end);
                }
            }
            Scope::Job(..) => {}
        }
        Ok(job(7))
    }

    #[zbus(signal)]
    async fn job_removed(
        emitter: &zbus::object_server::SignalEmitter<'_>,
        id: u32,
        job: zbus::zvariant::OwnedObjectPath,
        unit: &str,
        result: &str,
    ) -> zbus::Result<()>;
}

impl World {
    async fn systemd(&self, scope: Scope) -> (zbus::Connection, Arc<Mutex<Vec<Unit>>>) {
        let calls: Arc<Mutex<Vec<Unit>>> = Default::default();
        let systemd = Systemd {
            calls: calls.clone(),
            scope,
            subscribed: false,
        };
        let connection = zbus::connection::Builder::address(self.bus.address.as_str())
            .unwrap()
            .serve_at("/org/freedesktop/systemd1", systemd)
            .unwrap()
            .name("org.freedesktop.systemd1")
            .unwrap()
            .build()
            .await
            .unwrap();
        (connection, calls)
    }

    /// A helper that idles out soon, with an app that stays after Return.
    async fn helper_with_a_staying_app(&self) -> Helper {
        self.helper(&[
            ("SWITCHYARD_LAUNCHER_IDLE_MS", "300"),
            ("SWITCHYARD_LAUNCHER_FORGET_MS", "100"),
            ("FAKE_SWITCHYARD_STAY", "20"),
        ])
        .await
    }

    async fn run_a_staying_app(&self, helper: &Helper) -> u32 {
        helper.run("show").await;
        self.started().await["#pid"].parse().unwrap()
    }
}

const DONE: Scope = Scope::Job("done", Duration::ZERO);

fn alive(pid: u32) -> bool {
    process(pid).is_some_and(|(state, _)| state != 'Z')
}

/// Ends a stand-in app that this test started.
fn end(pid: u32) {
    let _ = Command::new("/bin/kill").arg(pid.to_string()).status();
}

/// Under dbus-broker the app would else be ended together with the idle helper.
#[tokio::test]
async fn without_a_confirmed_scope_the_helper_stays_as_long_as_the_app() {
    let cases = [
        ("no systemd", None),
        ("refused", Some(Scope::Refused)),
        ("no answer", Some(Scope::NoAnswer)),
        ("job failed", Some(Scope::Job("failed", Duration::ZERO))),
        (
            "job failed late",
            Some(Scope::Job("dependency", Duration::from_millis(200))),
        ),
    ];
    for (case, scope) in cases {
        let world = World::new();
        let _systemd = match scope {
            Some(scope) => Some(world.systemd(scope).await),
            None => None,
        };
        let mut helper = world.helper_with_a_staying_app().await;
        let start = Instant::now();
        let app = world.run_a_staying_app(&helper).await;
        assert!(start.elapsed() < Duration::from_millis(500), "{case}");
        assert!(
            helper.ended(Duration::from_millis(1200)).await.is_none(),
            "{case}: the helper left its app"
        );
        assert!(alive(app), "{case}");
        end(app);
        assert!(
            helper.ended(Duration::from_secs(3)).await.is_some(),
            "{case}: the helper stayed without its app"
        );
    }
}

#[tokio::test]
async fn with_a_confirmed_scope_the_helper_goes_and_the_app_lives_on() {
    for after in [Duration::ZERO, Duration::from_millis(1200)] {
        let world = World::new();
        let _systemd = world.systemd(Scope::Job("done", after)).await;
        let mut helper = world.helper_with_a_staying_app().await;
        let start = Instant::now();
        let app = world.run_a_staying_app(&helper).await;
        assert!(start.elapsed() < Duration::from_millis(500), "{after:?}");
        let ended = helper.ended(Duration::from_secs(5)).await;
        let lived = alive(app);
        end(app);
        assert!(ended.is_some(), "{after:?}: the helper stayed");
        assert!(start.elapsed() >= after, "it left before the job was done");
        assert!(lived, "the app ended with the helper");
    }
}

#[tokio::test]
async fn a_second_start_that_hands_over_and_ends_lets_the_helper_go() {
    let world = World::new();
    let mut helper = world
        .helper(&[("SWITCHYARD_LAUNCHER_IDLE_MS", "300")])
        .await;
    helper.run("show").await;
    world.started().await;
    assert!(helper.ended(Duration::from_secs(2)).await.is_some());
}

#[tokio::test]
async fn the_helper_stays_until_the_last_of_its_apps_ends() {
    let world = World::new();
    world.core(|words| Reply::Entries(new_line(words)));
    let mut helper = world.helper_with_a_staying_app().await;
    let first = world.run_a_staying_app(&helper).await;
    let second = world.run_a_staying_app(&helper).await;
    // an offered text that comes and is forgotten does not take the apps' hold with it
    helper.matches("agent something").await;
    helper.call(KRUNNER, "Teardown", &()).await;
    end(first);
    let stayed = helper.ended(Duration::from_millis(1000)).await.is_none();
    end(second);
    assert!(stayed, "the helper left the second app");
    assert!(helper.ended(Duration::from_secs(3)).await.is_some());
}

/// So that the app lives on when systemd ends the unit of the idle helper.
#[tokio::test]
async fn the_started_app_is_given_a_scope_of_its_own() {
    let world = World::new();
    let (_systemd, calls) = world.systemd(DONE).await;
    let helper = world.helper(&[]).await;

    helper.run("show").await;
    let pid: u32 = world.started().await["#pid"].parse().unwrap();
    // asked after Return was answered
    let asked = Instant::now();
    while calls.lock().unwrap().is_empty() && asked.elapsed() < Duration::from_secs(5) {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let calls = calls.lock().unwrap();
    assert_eq!(calls.len(), 1);
    assert_eq!(
        calls[0].name,
        format!("app-com.rcsslabs.switchyard-{pid}.scope")
    );
    assert_eq!(calls[0].mode, "fail");
    let property = |name: &str| calls[0].properties[name].try_clone().unwrap();
    assert_eq!(Vec::<u32>::try_from(property("PIDs")).unwrap(), [pid]);
    assert_eq!(
        String::try_from(property("CollectMode")).unwrap(),
        "inactive-or-failed"
    );
    assert_eq!(calls[0].properties.len(), 2);
}

#[tokio::test]
async fn without_systemd_on_the_bus_nothing_changes() {
    let world = World::new();
    let helper = world.helper(&[]).await;
    let start = Instant::now();
    helper.run("show").await;
    assert!(start.elapsed() < Duration::from_millis(250));
    world.started().await;
    assert_eq!(helper.stderr(), "");
}
