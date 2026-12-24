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
    ("yarn", "echo \"in $(basename \"$PWD\")\""),
    ("uv", "sleep 30"),
    (
        "helm",
        "echo \"helm 3 $API_TOKEN ghp_MARKERTOKEN01234567890\"",
    ),
    ("mytool", "echo mytool 9"),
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
    assert_eq!(node["agent"]["version"], "v20.1.0");
    assert_eq!(node["terminal"]["version"], "v22.0.0");
    let pnpm = tool(&t, "pnpm");
    assert_eq!(
        (&pnpm["agent"], &pnpm["differs"]),
        (&Value::Null, &json!(true))
    );
    // Asked in the agent's folder.
    let scratch = rig.ok("sessions.get", json!({"id": id})).await;
    let folder = scratch["path"]
        .as_str()
        .unwrap()
        .rsplit('/')
        .next()
        .unwrap();
    assert_eq!(tool(&t, "yarn")["agent"]["version"], format!("in {folder}"));
    assert_eq!(tool(&t, "uv")["agent"]["problem"], "no answer in 5 seconds");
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
async fn no_value_of_a_variable_is_in_any_answer_or_file() {
    let shell = "export API_TOKEN=MARKERSECRET99 PLAIN=MARKERVALUE77";
    let mut rig = computer(shell, PROGRAMS).await;
    let id = agent(&mut rig).await;
    let t = read(&mut rig, &id, false).await;
    assert!(tool(&t, "helm")["agent"]["version"]
        .as_str()
        .unwrap()
        .starts_with("helm 3 "));
    let all = format!("{t}{}", all_text(&rig.cfg.data_dir));
    for secret in ["MARKERSECRET99", "MARKERVALUE77", "MARKERTOKEN"] {
        assert!(!all.contains(secret), "{secret} got out");
    }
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
    assert_eq!(tool(&after, "mytool")["agent"]["version"], "mytool 9");
    rig.ok("agents.refresh_path", json!({})).await;
}
