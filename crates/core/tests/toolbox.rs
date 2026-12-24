//! The tools an agent finds, beside those of the owner's terminal. A stand-in shell and stand-in
//! programs in a home of their own.

mod common;

use common::direct::{id_of, Rig};
use common::insight::{all_text, computer, home, script};
use common::Client;
use serde_json::{json, Value};

/// In the folder of an agent the owner's shell loads more, as a version manager does.
const IN_THE_FOLDER: &str = r#"case "$PWD" in */scratch/*) PATH="$HOME/there:$PATH" ;; esac
export PATH MARK_OF_OWNER=MARKERVALUE77"#;

const PROGRAMS: &[(&str, &str)] = &[
    ("node", "echo v20.1.0"),
    (
        "yarn",
        "case \"$PWD\" in */scratch/*) echo 1.0.1 ;; *) echo 1.0.0 ;; esac",
    ),
    ("uv", "sleep 30"),
    (
        "helm",
        "echo \"helm 3 $API_TOKEN ghp_MARKERTOKEN01234567890\"",
    ),
    ("mytool", "echo mytool, version 9.1"),
];

async fn agent(rig: &mut Rig) -> String {
    let s = rig
        .create(json!({"kind": "scratch"}), json!({"first_prompt": "x"}))
        .await;
    id_of(&s)
}

async fn read(rig: &mut Rig, id: &str, refresh: bool) -> Value {
    let mut refresh = refresh;
    for _ in 0..600 {
        let t = rig
            .ok("sessions.toolbox", json!({"id": id, "refresh": refresh}))
            .await;
        refresh = false;
        if t["state"] != "reading" {
            return t;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    panic!("the tools are not read");
}

fn tool<'a>(toolbox: &'a Value, name: &str) -> &'a Value {
    toolbox["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == name)
        .unwrap_or_else(|| panic!("no {name}: {toolbox}"))
}

#[tokio::test]
async fn the_tools_of_the_agent_are_compared_with_those_of_the_terminal() {
    let mut rig = computer(IN_THE_FOLDER, PROGRAMS).await;
    let there = home(&rig).join("there");
    script(&there.join("node"), "echo v22.0.0");
    script(&there.join("pnpm"), "echo 9.0.0");
    let ping = rig.ok("system.ping", json!({})).await;
    assert!(ping["capabilities"]
        .as_array()
        .unwrap()
        .contains(&json!("toolbox")));
    let id = agent(&mut rig).await;
    let mut listener = Client::connect(&rig.cfg.socket_path).await;
    listener.send(1, "events.subscribe", json!({})).await;
    listener.recv().await;
    let first = rig.ok("sessions.toolbox", json!({"id": id})).await;
    assert_eq!(first["state"], "reading", "{first}");
    loop {
        let line = listener.recv().await.unwrap();
        if line["params"]["type"] == "toolbox_changed" {
            assert_eq!(line["params"]["data"]["session_id"], id.as_str());
            break;
        }
    }
    let t = read(&mut rig, &id, false).await;
    assert_eq!(t["state"], "ready");

    let node = tool(&t, "node");
    assert_eq!(node["differs"], true, "{node}");
    assert_eq!(node["agent"]["version"], "node 20.1.0");
    assert_eq!(node["terminal"]["version"], "node 22.0.0");
    let pnpm = tool(&t, "pnpm");
    assert_eq!(
        (&pnpm["agent"], &pnpm["differs"]),
        (&Value::Null, &json!(true))
    );
    assert!(t["path"]["terminal"][0]
        .as_str()
        .unwrap()
        .ends_with("/there"));
    let variable = |name: &str| {
        t["variables"]
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["name"] == name)
            .cloned()
            .unwrap_or_else(|| panic!("no {name}: {t}"))
    };
    assert_eq!(variable("MARK_OF_OWNER")["source"], "from your shell");
    assert_eq!(variable("PATH")["differs"], true);
    assert_eq!(variable("SWITCHYARD_SOCKET")["source"], "from Switchyard");
    assert_eq!(variable("SWITCHYARD_SOCKET")["only_agent"], true);
}

#[tokio::test]
async fn versions_are_asked_in_the_agents_folder() {
    let mut rig = computer("", PROGRAMS).await;
    let id = agent(&mut rig).await;
    let t = read(&mut rig, &id, false).await;
    assert_eq!(tool(&t, "yarn")["agent"]["version"], "yarn 1.0.1", "{t}");
}

#[tokio::test]
async fn a_hanging_tool_is_no_answer() {
    let mut rig = computer("", PROGRAMS).await;
    let id = agent(&mut rig).await;
    let t = read(&mut rig, &id, false).await;
    assert_eq!(tool(&t, "uv")["agent"]["problem"], "no answer in 5 seconds");
}

#[derive(Clone, Default)]
struct Log(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);

impl std::io::Write for Log {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Programs that print the value of a variable where their version belongs.
const TALKATIVE: &[(&str, &str)] = &[
    ("node", "echo \"v20.1.0 $DATABASE_URL\""),
    ("npm", "echo \"$SENTRY_DSN 10.2.3\""),
    ("pnpm", "echo \"$SHORT\""),
    ("yarn", "echo \"$NPM_AUTH\" >&2"),
    ("gcloud", "echo \"1.1.0-$SHORT\""),
    ("go", "echo \"go version go1.22.1 $PLAIN\""),
    ("uv", "echo \"uv:$PLAIN\""),
    (
        "helm",
        "echo \"helm 3.14.0 $API_TOKEN ghp_MARKERTOKEN01234567890\"",
    ),
    ("jq", "echo \"$PLAIN\" >&2; echo jq-1.7"),
    ("rg", "echo \"$ADDRESS\""),
    ("make", "echo \"$NUMBER\""),
    ("cargo", "echo \"$CODE\""),
    ("rustc", "echo \"$BUILD\""),
    ("gradle", "echo CODE=991.882x BUILD=v31.41.59"),
    ("ruby", "echo 991.882x"),
];

#[tokio::test]
async fn no_value_of_a_variable_is_in_any_answer_log_or_file() {
    let log = Log::default();
    let into = log.clone();
    let _ = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_writer(move || into.clone())
        .try_init();
    let shell = "export API_TOKEN=MARKERSECRET99 PLAIN=MARKERVALUE77 SHORT=MRKQ \
                 DATABASE_URL=postgres://u:MARKERDBPASS@10.9.8.7/db \
                 SENTRY_DSN=https://MARKERDSN@sentry.example/1 NPM_AUTH=MARKERAUTH44 \
                 ADDRESS=redis://10.9.8.7:6379 NUMBER=48151.62342 \
                 CODE=991.882x BUILD=v31.41.59";
    let mut rig = computer(shell, TALKATIVE).await;
    let id = agent(&mut rig).await;
    let t = read(&mut rig, &id, false).await;
    let version = |name: &str| tool(&t, name)["agent"]["version"].clone();
    assert_eq!(version("node"), "node 20.1.0", "{t}");
    assert_eq!(version("go"), "go 1.22.1");
    assert_eq!(version("helm"), "helm 3.14.0");
    assert_eq!(version("jq"), "jq 1.7");
    assert_eq!(version("gcloud"), "gcloud 1.1.0");
    for silent in [
        "pnpm", "yarn", "uv", "rg", "make", "cargo", "rustc", "gradle", "ruby",
    ] {
        assert_eq!(version(silent), Value::Null, "{silent}");
        assert_eq!(
            tool(&t, silent)["agent"]["problem"],
            "answered, no version",
            "{silent}"
        );
    }
    let log = String::from_utf8_lossy(&log.0.lock().unwrap()).into_owned();
    let all = format!("{t}{}{log}", all_text(&rig.cfg.data_dir));
    for secret in [
        "MARKERSECRET99",
        "MARKERVALUE77",
        "MARKERTOKEN",
        "MRKQ",
        "MARKERDBPASS",
        "MARKERDSN",
        "MARKERAUTH44",
        "10.9.8.7",
        "48151",
        "991.882",
        "31.41.59",
    ] {
        assert!(!all.contains(secret), "{secret} got out");
    }
}

#[tokio::test]
async fn after_a_restart_it_says_what_a_start_would_get_and_writes_nothing() {
    let mut rig = computer("", PROGRAMS).await;
    rig.ok(
        "credentials.save",
        json!({"binding": {"name": "ops", "kind": "aws_role", "ttl_seconds": 900,
            "reference": "arn:aws:iam::123456789012:role/ops",
            "aws_source_profile": "base", "aws_region": "eu-west-1"}}),
    )
    .await;
    let id = agent(&mut rig).await;
    let before = read(&mut rig, &id, false).await;
    assert_eq!(before["notes"], Value::Null, "{before}");
    let written = aws_configs(&rig.cfg.data_dir);
    assert!(!written.is_empty(), "the start writes the file");
    rig.stop_core().await;
    rig.start_core().await;
    for file in &written {
        std::fs::remove_file(file).unwrap();
    }
    let after = read(&mut rig, &id, false).await;
    assert!(
        after["notes"].to_string().contains("would get now"),
        "{after}"
    );
    assert_eq!(
        aws_configs(&rig.cfg.data_dir),
        Vec::<std::path::PathBuf>::new()
    );
    assert!(after["variables"]
        .as_array()
        .unwrap()
        .iter()
        .any(|v| v["name"] == "AWS_CONFIG_FILE"));
}

fn aws_configs(folder: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut all = Vec::new();
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let path = entry.path();
        match entry.file_type() {
            Ok(t) if t.is_dir() => all.extend(aws_configs(&path)),
            _ if entry.file_name() == "aws-config" => all.push(path),
            _ => {}
        }
    }
    all
}

#[tokio::test]
async fn the_owners_names_are_asked_too_and_one_with_a_slash_is_refused() {
    let mut rig = computer("", PROGRAMS).await;
    for names in [json!(["../sh"]), json!(["a b"]), json!([""])] {
        let params = json!({"settings": {"toolbox_names": names}});
        let refused = rig.client.call(1, "settings.save", params).await;
        assert_eq!(refused["error"]["code"], -32602, "{refused}");
    }
    let id = agent(&mut rig).await;
    let before = read(&mut rig, &id, false).await;
    assert!(before["tools"]
        .as_array()
        .unwrap()
        .iter()
        .all(|t| t["name"] != "mytool"));
    rig.ok(
        "settings.save",
        json!({"settings": {"toolbox_names": ["mytool"]}}),
    )
    .await;
    let after = read(&mut rig, &id, true).await;
    assert_eq!(tool(&after, "mytool")["agent"]["version"], "mytool 9.1");
    rig.ok("agents.refresh_path", json!({})).await;
}
