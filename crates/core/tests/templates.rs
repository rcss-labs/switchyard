//! Templates: the five that are there from the start, and what the owner makes of them.

mod common;
use common::direct::config;
use common::{private_tempdir, Client};
use serde_json::{json, Value};
use std::sync::Arc;
use switchyard_core::app::{self, CoreHandle};
use switchyard_core::config::CoreConfig;
use switchyard_intake::{FakeHttp, HttpResponse};
use switchyard_proto::error_code;
use switchyard_secrets::{Broker, CommandOutput, CommandRunner, CommandSpec, Platform, Secret};
use switchyard_store::Store;

struct NoCommands;
impl CommandRunner for NoCommands {
    fn run(&self, _: &CommandSpec) -> std::io::Result<CommandOutput> {
        Ok(CommandOutput {
            code: Some(44),
            stdout: Secret::new(String::new()),
            stderr: String::new(),
        })
    }
}

async fn start(cfg: &CoreConfig) -> CoreHandle {
    std::fs::create_dir_all(&cfg.data_dir).unwrap();
    let store = Arc::new(Store::open(cfg.db_path()).unwrap());
    let broker = Arc::new(Broker::new(Arc::new(NoCommands)).with_platform(Platform::MacOs));
    let http = Arc::new(FakeHttp::new(|_| HttpResponse::json(404, &json!({}))));
    app::start(cfg.clone(), store, broker, http)
        .await
        .unwrap_or_else(|e| panic!("{e}"))
}

async fn ok(client: &mut Client, method: &str, params: Value) -> Value {
    let answer = client.call(1, method, params).await;
    assert!(answer.get("error").is_none(), "{method} failed: {answer}");
    answer["result"].clone()
}

fn names(list: &Value) -> Vec<&str> {
    let all = list.as_array().unwrap().iter();
    all.map(|t| t["name"].as_str().unwrap()).collect()
}

const FIRST: [&str; 5] = [
    "Review a pull request",
    "Find a bug",
    "Upgrade dependencies",
    "Explain this repository",
    "Write tests",
];

#[tokio::test]
async fn templates_are_kept_in_the_owners_order_and_a_deleted_one_stays_deleted() {
    let dir = private_tempdir();
    std::fs::create_dir_all(dir.path().join("home")).unwrap();
    let cfg = config(dir.path());
    let core = start(&cfg).await;
    let mut client = Client::connect(&cfg.socket_path).await;
    let mut watcher = Client::connect(&cfg.socket_path).await;
    watcher.call(1, "events.subscribe", Value::Null).await;

    let first = ok(&mut client, "templates.list", Value::Null).await;
    assert_eq!(names(&first), FIRST);
    let gone = first[1]["id"].clone();
    ok(&mut client, "templates.delete", json!({"id": gone})).await;
    let told = watcher.recv().await.unwrap();
    assert_eq!(told["params"]["type"], "templates_changed", "{told}");

    let hebrew = json!({"name": "בדיקה", "workspace": "folder", "repo_path": "/gone",
        "host": "gone", "first_prompt": "תקן את {הבאג}"});
    let made = ok(&mut client, "templates.save", json!({"template": hebrew})).await;
    assert_eq!(made["color"], "grey");
    let id = made["id"].as_str().unwrap().to_string();
    assert!(!id.is_empty());
    let mut changed = made.clone();
    changed["color"] = "pink".into();
    ok(&mut client, "templates.save", json!({"template": changed})).await;

    let sorted = ok(
        &mut client,
        "templates.sort",
        json!({"ids": [id, "unknown"]}),
    )
    .await;
    assert_eq!(sorted[0], changed);
    assert_eq!(sorted.as_array().unwrap().len(), 5);

    for bad in [
        json!({"name": " ", "workspace": "scratch"}),
        json!({"name": "x", "workspace": "scratch", "color": "beige"}),
        json!({"name": "x", "workspace": "scratch", "first_prompt": "a".repeat(40_000)}),
    ] {
        let answer = client
            .call(1, "templates.save", json!({"template": bad}))
            .await;
        assert_eq!(
            answer["error"]["code"],
            error_code::INVALID_PARAMS,
            "{answer}"
        );
    }

    drop((client, watcher));
    core.stop().await;
    let _core = start(&cfg).await;
    let mut client = Client::connect(&cfg.socket_path).await;
    let after = ok(&mut client, "templates.list", Value::Null).await;
    assert_eq!(after, sorted);
}

#[tokio::test]
async fn a_template_is_made_of_a_sessions_settings_and_first_message() {
    let dir = private_tempdir();
    std::fs::create_dir_all(dir.path().join("home")).unwrap();
    let cfg = config(dir.path());
    let _core = start(&cfg).await;
    let mut client = Client::connect(&cfg.socket_path).await;
    let session = ok(
        &mut client,
        "sessions.create",
        json!({"workspace": {"kind": "folder", "path": "/tmp/nowhere"}, "name": "nightly",
               "first_prompt": "look around"}),
    )
    .await;
    let made = ok(
        &mut client,
        "templates.from_session",
        json!({"id": session["id"]}),
    )
    .await;
    assert_eq!(made["id"], "");
    assert_eq!(
        (&made["name"], &made["workspace"], &made["repo_path"]),
        (&json!("nightly"), &json!("folder"), &json!("/tmp/nowhere"))
    );
    assert_eq!(made["first_prompt"], "look around");
    assert_eq!(made["agent"], "claude");
    let list = ok(&mut client, "templates.list", Value::Null).await;
    assert_eq!(names(&list), FIRST);
}
