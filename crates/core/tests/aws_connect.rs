//! Connecting AWS through the owner's SSO profiles. `aws` is a stand-in, and the configuration
//! file is in a temporary folder.

mod common;
use common::direct::{config, until};
use common::{private_tempdir, Client};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;
use switchyard_core::app::{self, CoreHandle};
use switchyard_core::config::CoreConfig;
use switchyard_intake::{FakeHttp, HttpResponse};
use switchyard_secrets::{
    Broker, CommandOutput, CommandRunner, CommandSpec, KeychainBackend, KeychainError, Platform,
    Secret,
};
use switchyard_store::Store;

const EXPIRED: &str = "The SSO login is expired.";
const NO_PROFILE: &str = "No SSO profile found. Run `aws configure sso`.";
const NEEDS_CLI: &str = "Switchyard needs the AWS CLI, version 2.";

#[derive(Clone, Copy, Default, PartialEq)]
enum Says {
    #[default]
    Works,
    Expired,
    Denied,
    Silent,
    OldCli,
    Missing,
}

#[derive(Default)]
struct World {
    /// What `sts get-caller-identity` does for a profile; a profile not named works.
    profiles: HashMap<String, Says>,
    /// The profiles asked, in order.
    asked: Vec<String>,
    unexpected: Vec<String>,
    /// While true, no question is answered.
    held: bool,
    running: usize,
    most: usize,
}

#[derive(Default)]
struct Aws {
    world: Mutex<World>,
    released: Condvar,
}

impl CommandRunner for Aws {
    fn run(&self, spec: &CommandSpec) -> std::io::Result<CommandOutput> {
        let output = |code, stdout: &str, stderr: &str| {
            Ok(CommandOutput {
                code: Some(code),
                stdout: Secret::new(stdout.into()),
                stderr: stderr.into(),
            })
        };
        // What the broker asks of other programs finds nothing.
        if spec.program != "aws" {
            return output(44, "", "");
        }
        let args: Vec<&str> = spec.args.iter().map(String::as_str).collect();
        let mut world = self.world.lock().unwrap();
        let profile = match args.as_slice() {
            ["sts", "get-caller-identity", "--profile", profile, ..] => profile.to_string(),
            _ => {
                world.unexpected.push(args.join(" "));
                return output(1, "", "unexpected");
            }
        };
        let browserless = spec
            .env_set
            .iter()
            .any(|(k, v)| k == "BROWSER" && v.expose() == "/usr/bin/false");
        if !browserless || !spec.env_remove_prefixes.iter().any(|p| p == "AWS_ROLE_") {
            world.unexpected.push("environment".into());
        }
        world.asked.push(profile.clone());
        world.running += 1;
        world.most = world.most.max(world.running);
        while world.held {
            world = self.released.wait(world).unwrap();
        }
        world.running -= 1;
        match world.profiles.get(&profile).copied().unwrap_or_default() {
            Says::Works => output(0, r#"{"Account":"111111111111"}"#, ""),
            Says::Expired => output(
                255,
                "",
                "Error loading SSO Token: Token for x has expired and refresh failed",
            ),
            Says::Denied => output(
                254,
                "",
                "An error occurred (ForbiddenException) when calling the GetRoleCredentials \
                 operation: No access",
            ),
            Says::Silent => output(255, "", "Could not connect to the endpoint URL"),
            Says::OldCli => output(252, "", "Unknown options: --no-cli-pager"),
            Says::Missing => Err(std::io::ErrorKind::NotFound.into()),
        }
    }
}

#[derive(Default)]
struct Keychain(Mutex<HashMap<String, Secret>>);

impl KeychainBackend for Keychain {
    fn get(&self, _: &str, account: &str) -> Result<Option<Secret>, KeychainError> {
        Ok(self.0.lock().unwrap().get(account).cloned())
    }
    fn exists(&self, s: &str, account: &str) -> Result<bool, KeychainError> {
        self.get(s, account).map(|v| v.is_some())
    }
    fn set(&self, _: &str, account: &str, value: &Secret) -> Result<(), KeychainError> {
        self.0.lock().unwrap().insert(account.into(), value.clone());
        Ok(())
    }
    fn delete(&self, _: &str, account: &str) -> Result<(), KeychainError> {
        self.0.lock().unwrap().remove(account);
        Ok(())
    }
}

/// A profile of the newer form, which signs in with the `sso-session` `session`.
fn profile(name: &str, account: &str, session: &str, region: &str) -> String {
    format!(
        "[profile {name}]\nsso_session = {session}\nsso_account_id = {account}\n\
         sso_role_name = Reader\nregion = {region}\n"
    )
}

/// Two accounts with a login of their own, and one that shares the first login.
fn three() -> String {
    [
        profile("production", "111111111111", "work", "eu-west-1"),
        profile("staging", "222222222222", "work", "eu-central-1"),
        profile("sandbox", "333333333333", "home", "eu-west-1"),
    ]
    .concat()
}

struct Rig {
    _dir: tempfile::TempDir,
    cfg: CoreConfig,
    core: Option<CoreHandle>,
    client: Client,
    aws: Arc<Aws>,
}

impl Drop for Rig {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            let unexpected = self.aws.world.lock().unwrap().unexpected.clone();
            assert!(unexpected.is_empty(), "{unexpected:?}");
        }
    }
}

async fn start(cfg: &CoreConfig, aws: Arc<Aws>) -> CoreHandle {
    let store = Arc::new(Store::open(cfg.db_path()).unwrap());
    let broker = Broker::new(aws)
        .with_platform(Platform::MacOs)
        .with_keychain(Arc::new(Keychain::default()));
    let http = FakeHttp::new(|_| HttpResponse::json(200, &json!({})));
    app::start(cfg.clone(), store, Arc::new(broker), Arc::new(http))
        .await
        .unwrap_or_else(|e| panic!("{e}"))
}

async fn rig(file: &str) -> Rig {
    let dir = private_tempdir();
    let root = dir.path().to_path_buf();
    std::fs::create_dir_all(root.join("home/.aws")).unwrap();
    let cfg = config(&root);
    std::fs::create_dir_all(&cfg.data_dir).unwrap();
    std::fs::write(&cfg.aws_config_file, file).unwrap();
    let aws = Arc::new(Aws::default());
    let core = start(&cfg, aws.clone()).await;
    let client = Client::connect(&cfg.socket_path).await;
    Rig {
        _dir: dir,
        cfg,
        core: Some(core),
        client,
        aws,
    }
}

impl Rig {
    async fn ok(&mut self, method: &str, params: Value) -> Value {
        let answer = self.client.call(1, method, params).await;
        assert!(answer.get("error").is_none(), "{method} failed: {answer}");
        answer["result"].clone()
    }

    async fn err(&mut self, method: &str, params: Value) -> Value {
        let answer = self.client.call(1, method, params).await;
        assert!(answer.get("error").is_some(), "should fail: {answer}");
        answer["error"].clone()
    }

    fn says(&self, profile: &str, says: Says) {
        let mut world = self.aws.world.lock().unwrap();
        world.profiles.insert(profile.into(), says);
    }

    fn asked(&self) -> Vec<String> {
        let mut asked = std::mem::take(&mut self.aws.world.lock().unwrap().asked);
        asked.sort();
        asked
    }

    fn write(&self, file: &str) {
        std::fs::write(&self.cfg.aws_config_file, file).unwrap();
    }

    async fn connect(&mut self) -> Value {
        self.ok("connectors.connect", json!({"name": "aws"})).await
    }

    async fn check(&mut self) -> Value {
        self.ok("connectors.check", json!({"name": "aws"})).await
    }

    async fn entry(&mut self) -> Value {
        let list = self.ok("connectors.list", json!({})).await;
        let entries = list.as_array().unwrap();
        entries.iter().find(|e| e["name"] == "aws").unwrap().clone()
    }

    async fn card(&mut self) -> Value {
        self.ok("aws.profiles", json!({})).await
    }

    async fn profile(&mut self, name: &str) -> Value {
        let card = self.card().await;
        let profiles = card["profiles"].as_array().unwrap();
        profiles.iter().find(|p| p["name"] == name).unwrap().clone()
    }

    async fn save(&mut self, change: impl FnOnce(&mut Value)) -> Value {
        let mut settings = self.ok("settings.get", Value::Null).await;
        change(&mut settings);
        self.ok("settings.save", json!({"settings": settings}))
            .await
    }

    async fn sources(&mut self) -> Value {
        self.ok("settings.get", Value::Null).await["enabled_sources"].clone()
    }

    async fn watch(&self) -> Client {
        let mut watcher = Client::connect(&self.cfg.socket_path).await;
        watcher.call(1, "events.subscribe", Value::Null).await;
        watcher
    }
}

/// How often `connectors_changed` came, and the notices of AWS, until it is quiet.
async fn heard(watcher: &mut Client) -> (usize, Vec<String>) {
    let (mut changed, mut notices) = (0, Vec::new());
    while let Ok(Some(line)) =
        tokio::time::timeout(Duration::from_millis(700), watcher.recv_forever()).await
    {
        let params = &line["params"];
        if params["type"] == "connectors_changed" {
            changed += 1;
        }
        if params["data"]["kind"] == "connector_refused" {
            assert_eq!(params["data"]["connector"], "aws");
            assert_eq!(params["data"]["title"], "AWS is not connected any more");
            notices.push(params["data"]["body"].as_str().unwrap().to_string());
        }
    }
    (changed, notices)
}

#[tokio::test]
async fn every_sso_profile_is_listed_and_on() {
    let file = three() + "[profile keys]\naws_access_key_id = x\n";
    let mut rig = rig(&file).await;
    let card = rig.card().await;
    assert_eq!(
        card["profiles"],
        json!([
            {"name": "production", "account_id": "111111111111", "region": "eu-west-1", "on": true},
            {"name": "staging", "account_id": "222222222222", "region": "eu-central-1", "on": true},
            {"name": "sandbox", "account_id": "333333333333", "region": "eu-west-1", "on": true},
        ])
    );
    assert_eq!(card["regions"], json!(["eu-west-1", "eu-central-1"]));
    assert!(card.get("next_cost_check").is_none(), "{card}");
    let entry = rig.entry().await;
    assert_eq!(
        entry,
        json!({"name": "aws", "is_set": false, "state": "not_set"})
    );
    assert_eq!(rig.asked(), Vec::<String>::new());
}

#[tokio::test]
async fn a_profile_added_later_appears_by_itself() {
    let mut rig = rig("").await;
    let card = rig.card().await;
    assert_eq!(card["profiles"], json!([]));
    assert_eq!(card["regions"], json!(["us-east-1"]));
    rig.write(&profile("later", "111111111111", "work", "eu-west-1"));
    assert_eq!(rig.profile("later").await["on"], true);
}

#[tokio::test]
async fn the_second_profile_of_an_account_is_off_and_says_why() {
    let file = profile("production", "111111111111", "work", "eu-west-1")
        + &profile("production-admin", "111111111111", "work", "us-east-1");
    let mut rig = rig(&file).await;
    let second = rig.profile("production-admin").await;
    assert_eq!(second["on"], false);
    assert_eq!(second["same_as"], "production");
    // Its region is not in use.
    assert_eq!(rig.card().await["regions"], json!(["eu-west-1"]));
    rig.connect().await;
    assert_eq!(rig.asked(), ["production"]);

    let swap =
        json!([{"name": "production-admin", "on": true}, {"name": "production", "on": false}]);
    rig.save(|s| s["aws"]["profiles"] = swap).await;
    let second = rig.profile("production-admin").await;
    assert_eq!(second["on"], true);
    assert!(second.get("same_as").is_none());
    let first = rig.profile("production").await;
    assert_eq!(first["on"], false);
    assert_eq!(first["same_as"], "production-admin");

    // Switched off, and no other switched on: none of the account is on.
    let off = json!([{"name": "production", "on": false}]);
    rig.save(|s| s["aws"]["profiles"] = off).await;
    for name in ["production", "production-admin"] {
        let profile = rig.profile(name).await;
        assert_eq!(profile["on"], false, "{profile}");
        assert!(profile.get("same_as").is_none(), "{profile}");
    }
}

#[tokio::test]
async fn connecting_needs_one_profile_that_answers() {
    let mut rig = rig(&three()).await;
    for name in ["production", "staging", "sandbox"] {
        rig.says(name, Says::Expired);
    }
    let mut watcher = rig.watch().await;
    let error = rig.err("connectors.connect", json!({"name": "aws"})).await;
    assert_eq!(error["code"], -32011, "{error}");
    assert_eq!(error["message"], EXPIRED);
    assert_eq!(
        error["data"],
        json!({"reason": EXPIRED, "command": "aws sso login --profile production"})
    );
    assert_eq!(rig.entry().await["state"], "not_set");
    assert_eq!(rig.sources().await, json!([]));
    assert_eq!(heard(&mut watcher).await, (0, vec![]));

    for name in ["production", "staging", "sandbox"] {
        rig.says(name, Says::Denied);
    }
    let error = rig.err("connectors.connect", json!({"name": "aws"})).await;
    assert_eq!(error["code"], -32011, "{error}");
    assert_eq!(
        error["message"],
        "The permission sso:GetRoleCredentials is missing."
    );
    for name in ["production", "staging", "sandbox"] {
        rig.says(name, Says::Silent);
    }
    let error = rig.err("connectors.connect", json!({"name": "aws"})).await;
    assert_eq!(error["code"], -32012, "{error}");

    rig.says("sandbox", Says::Works);
    let entry = rig.connect().await;
    assert_eq!(entry["state"], "connected", "{entry}");
    assert_eq!(entry["is_set"], true);
    assert_eq!(rig.sources().await, json!(["aws"]));
}

#[tokio::test]
async fn a_profile_that_is_refused_says_which_permission_is_missing() {
    let mut rig = rig(&three()).await;
    rig.says("staging", Says::Denied);
    assert_eq!(rig.connect().await["state"], "connected");
    assert_eq!(
        rig.profile("staging").await["problem"],
        "The permission sso:GetRoleCredentials is missing."
    );
    rig.says("staging", Says::Works);
    rig.check().await;
    assert!(rig.profile("staging").await.get("problem").is_none());
}

#[tokio::test]
async fn no_profile_and_no_aws_command_say_what_to_do() {
    let mut rig = rig("").await;
    let error = rig.err("connectors.connect", json!({"name": "aws"})).await;
    assert_eq!(
        (error["code"].as_i64(), error["message"].as_str()),
        (Some(-32011), Some(NO_PROFILE))
    );
    rig.write(&three());
    for says in [Says::Missing, Says::OldCli] {
        for name in ["production", "staging", "sandbox"] {
            rig.says(name, says);
        }
        let error = rig.err("connectors.connect", json!({"name": "aws"})).await;
        assert_eq!(
            (error["code"].as_i64(), error["message"].as_str()),
            (Some(-32012), Some(NEEDS_CLI))
        );
    }
    for name in ["production", "staging", "sandbox"] {
        rig.says(name, Says::Works);
    }
    rig.connect().await;
    for name in ["production", "staging", "sandbox"] {
        rig.says(name, Says::Missing);
    }
    let entry = rig.check().await;
    assert_eq!(entry["state"], "unreachable", "{entry}");
    assert_eq!(entry["problem"], NEEDS_CLI);
}

#[tokio::test]
async fn one_expired_login_of_two_leaves_the_state_connected() {
    let mut rig = rig(&three()).await;
    rig.says("sandbox", Says::Expired);
    let mut watcher = rig.watch().await;
    let entry = rig.connect().await;
    assert_eq!(entry["state"], "connected", "{entry}");
    assert!(entry.get("problem").is_none(), "{entry}");
    let sandbox = rig.profile("sandbox").await;
    assert_eq!(sandbox["problem"], EXPIRED);
    assert_eq!(sandbox["command"], "aws sso login --profile sandbox");
    assert!(rig.profile("production").await.get("problem").is_none());
    assert_eq!(heard(&mut watcher).await.1, [EXPIRED]);

    rig.says("production", Says::Expired);
    rig.says("staging", Says::Expired);
    let entry = rig.check().await;
    assert_eq!(entry["state"], "refused", "{entry}");
    assert_eq!(entry["problem"], EXPIRED);
    assert_eq!(entry["command"], "aws sso login --profile production");
    assert_eq!(heard(&mut watcher).await.1, [EXPIRED]);
}

#[tokio::test]
async fn an_expired_login_is_told_once() {
    let file = [
        profile("one", "111111111111", "work", "eu-west-1"),
        profile("two", "222222222222", "work", "eu-west-1"),
        profile("three", "333333333333", "work", "eu-west-1"),
    ]
    .concat();
    let mut rig = rig(&file).await;
    rig.connect().await;
    let mut watcher = rig.watch().await;
    for name in ["one", "two", "three"] {
        rig.says(name, Says::Expired);
    }
    assert_eq!(rig.check().await["state"], "refused");
    for name in ["one", "two", "three"] {
        let profile = rig.profile(name).await;
        assert_eq!(profile["problem"], EXPIRED);
        assert_eq!(profile["command"], "aws sso login --profile one");
    }
    assert_eq!(heard(&mut watcher).await, (1, vec![EXPIRED.to_string()]));
    rig.check().await;
    assert_eq!(heard(&mut watcher).await, (0, vec![]));

    // Also not again after a restart.
    rig.core.take().unwrap().stop().await;
    rig.core = Some(start(&rig.cfg, rig.aws.clone()).await);
    rig.client = Client::connect(&rig.cfg.socket_path).await;
    let mut watcher = rig.watch().await;
    let entry = rig.entry().await;
    assert_eq!(entry["state"], "refused", "{entry}");
    assert_eq!(entry["is_set"], true);
    rig.check().await;
    assert_eq!(heard(&mut watcher).await, (0, vec![]));

    for name in ["one", "two", "three"] {
        rig.says(name, Says::Works);
    }
    assert_eq!(rig.check().await["state"], "connected");
    assert!(rig.profile("two").await.get("command").is_none());
    assert_eq!(heard(&mut watcher).await, (1, vec![]));
    rig.says("one", Says::Expired);
    rig.says("two", Says::Expired);
    rig.says("three", Says::Expired);
    rig.check().await;
    assert_eq!(heard(&mut watcher).await.1, [EXPIRED]);
}

#[tokio::test]
async fn a_name_that_needs_it_is_quoted_in_the_command() {
    let file = "[profile \"two words\"]\nsso_session = work\nsso_account_id = 111111111111\n\
                [profile other]\nsso_session = home\nsso_account_id = 222222222222\n";
    let mut rig = rig(file).await;
    rig.says("two words", Says::Expired);
    rig.connect().await;
    assert_eq!(
        rig.profile("two words").await["command"],
        "aws sso login --profile 'two words'"
    );
}

#[tokio::test]
async fn the_card_says_how_often_and_how_much() {
    let file: String = (1..=4)
        .map(|n| {
            let name = format!("p{n}");
            profile(&name, &format!("{n}11111111111"), "work", "eu-west-1")
        })
        .collect();
    let mut rig = rig(&file).await;
    let card = rig.card().await;
    assert_eq!(card["round_seconds"], 120);
    assert_eq!(card["cost_per_month_usd"], 1.2);
    let regions = json!(["eu-west-1", "eu-central-1", "us-east-1"]);
    rig.save(|s| s["aws"]["regions"] = regions.clone()).await;
    let card = rig.card().await;
    assert_eq!(card["regions"], regions);
    assert_eq!(card["round_seconds"], 144);
    assert_eq!(card["cost_per_month_usd"], 1.2);

    // Only the named profiles that are on, also while costs are not asked.
    rig.save(|s| {
        s["aws"]["cost_profiles"] = json!(["p1", "p2", "p3", "gone"]);
        s["aws"]["profiles"] = json!([{"name": "p3", "on": false}]);
        s["aws"]["costs"] = json!(false);
    })
    .await;
    let card = rig.card().await;
    assert_eq!(card["round_seconds"], 120);
    assert_eq!(card["cost_per_month_usd"], 0.6);
}

#[tokio::test]
async fn disconnecting_keeps_the_owners_file_as_it_was() {
    let file = format!("# mine\n{}\n   \n", three());
    let mut rig = rig(&file).await;
    rig.says("sandbox", Says::Expired);
    rig.connect().await;
    let entry = rig
        .ok("connectors.disconnect", json!({"name": "aws"}))
        .await;
    assert_eq!(
        entry,
        json!({"name": "aws", "is_set": false, "state": "not_set"})
    );
    assert_eq!(rig.sources().await, json!([]));
    assert!(rig.profile("sandbox").await.get("problem").is_none());
    assert_eq!(
        std::fs::read(&rig.cfg.aws_config_file).unwrap(),
        file.as_bytes()
    );
    rig.asked();
    // Nothing is asked for what is not connected.
    assert_eq!(rig.check().await["state"], "not_set");
    assert_eq!(rig.asked(), Vec::<String>::new());
}

#[tokio::test]
async fn the_source_is_on_when_aws_is_connected_and_a_kind_is_on() {
    let mut rig = rig(&three()).await;
    // Not connected: a client cannot turn it on.
    let saved = rig.save(|s| s["enabled_sources"] = json!(["aws"])).await;
    assert_eq!(saved["enabled_sources"], json!([]));
    assert_eq!(rig.sources().await, json!([]));
    rig.connect().await;
    assert_eq!(rig.sources().await, json!(["aws"]));
    let saved = rig.save(|s| s["enabled_sources"] = json!(["jira"])).await;
    assert_eq!(saved["enabled_sources"], json!(["jira", "aws"]));
    let saved = rig.save(|s| s["aws"]["alarms"] = json!(false)).await;
    assert_eq!(saved["enabled_sources"], json!(["jira", "aws"]));
    let saved = rig.save(|s| s["aws"]["costs"] = json!(false)).await;
    assert_eq!(saved["enabled_sources"], json!(["jira"]));
    let saved = rig.save(|s| s["aws"]["alarms"] = json!(true)).await;
    assert_eq!(saved["enabled_sources"], json!(["jira", "aws"]));
}

#[tokio::test]
async fn connectors_changed_follows_a_change_and_nothing_else() {
    let mut rig = rig(&three()).await;
    let mut watcher = rig.watch().await;
    rig.connect().await;
    assert_eq!(heard(&mut watcher).await.0, 1);
    rig.check().await;
    rig.card().await;
    rig.save(|s| s["poll_interval_seconds"] = json!(300)).await;
    assert_eq!(heard(&mut watcher).await.0, 0);
    rig.save(|s| s["aws"]["regions"] = json!(["us-east-1"]))
        .await;
    assert_eq!(heard(&mut watcher).await.0, 1);
    rig.says("sandbox", Says::Denied);
    rig.check().await;
    assert_eq!(heard(&mut watcher).await.0, 1);
    rig.write(&profile("new", "111111111111", "work", "eu-west-1"));
    rig.check().await;
    assert_eq!(heard(&mut watcher).await.0, 1);
    rig.ok("connectors.disconnect", json!({"name": "aws"}))
        .await;
    assert_eq!(heard(&mut watcher).await.0, 1);
}

#[tokio::test]
async fn the_next_cost_check_comes_from_the_stored_times() {
    let mut rig = rig(&three()).await;
    let store = Store::open(rig.cfg.db_path()).unwrap();
    let at = |text: &str| text.parse().unwrap();
    store
        .note_cost_question("staging", at("2026-12-25T09:10:00Z"))
        .unwrap();
    store
        .note_cost_question("production", at("2026-12-25T11:00:00Z"))
        .unwrap();
    // None is planned before AWS is connected.
    assert!(rig.card().await.get("next_cost_check").is_none());
    rig.connect().await;
    assert_eq!(rig.card().await["next_cost_check"], "2026-12-26T09:10:00Z");
    rig.save(|s| s["aws"]["cost_profiles"] = json!(["production"]))
        .await;
    assert_eq!(rig.card().await["next_cost_check"], "2026-12-26T11:00:00Z");
    rig.save(|s| s["aws"]["costs"] = json!(false)).await;
    assert!(rig.card().await.get("next_cost_check").is_none());
}

#[tokio::test]
async fn at_most_four_profiles_are_asked_at_once_and_closing_cancels() {
    let file: String = (1..=9)
        .map(|n| {
            let name = format!("p{n}");
            profile(&name, &format!("{n}11111111111"), "work", "eu-west-1")
        })
        .collect();
    let mut rig = rig(&file).await;
    rig.aws.world.lock().unwrap().held = true;
    let mut closing = Client::connect(&rig.cfg.socket_path).await;
    closing
        .send(1, "connectors.connect", json!({"name": "aws"}))
        .await;
    let aws = rig.aws.clone();
    until("four questions", || aws.world.lock().unwrap().running == 4).await;
    // A moment for one too many.
    tokio::time::sleep(Duration::from_millis(300)).await;
    drop(closing);
    tokio::time::sleep(Duration::from_millis(300)).await;
    rig.aws.world.lock().unwrap().held = false;
    rig.aws.released.notify_all();
    until("the questions ended", || {
        aws.world.lock().unwrap().running == 0
    })
    .await;
    assert_eq!(rig.aws.world.lock().unwrap().most, 4);
    assert_eq!(rig.entry().await["state"], "not_set");
    // The other five were never asked.
    assert_eq!(rig.asked().len(), 4);
    assert_eq!(rig.connect().await["state"], "connected");
    assert_eq!(rig.asked().len(), 9);
}
