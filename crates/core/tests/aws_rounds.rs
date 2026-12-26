//! The rounds that ask AWS. `aws` and the computer's clock are stand-ins, the accounts are
//! invented, and nothing reads `~/.aws`.

mod common;
use chrono::{DateTime, SecondsFormat, TimeDelta, Utc};
use common::direct::config;
use common::{private_tempdir, Client, PATIENCE};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;
use switchyard_core::app::{self, CoreHandle};
use switchyard_core::config::CoreConfig;
use switchyard_core::engine::Engine;
use switchyard_intake::FakeHttp;
use switchyard_proto::{Settings, SourceItem, SourceKind};
use switchyard_secrets::{
    Broker, CommandOutput, CommandRunner, CommandSpec, KeychainBackend, KeychainError, Platform,
    Secret,
};
use switchyard_store::Store;

const ONE: &str = "111111111111";
const TWO: &str = "222222222222";
const THREE: &str = "333333333333";
const WEST: &str = "eu-west-1";
const CENTRAL: &str = "eu-central-1";

// ---- The stand-in for `aws` ----

#[derive(Clone, Copy, PartialEq)]
enum Answer {
    Refused,
    Silent,
    Expired,
    Slow,
}

#[derive(Default)]
struct World {
    /// How many tag questions are answered before AWS asks to slow down.
    tags_left: Option<usize>,
    /// Firing alarms, by account and region.
    firing: BTreeMap<(String, String), Vec<Value>>,
    /// The tags of an alarm, by ARN.
    tags: BTreeMap<String, Vec<(String, String)>>,
    anomalies: BTreeMap<String, Vec<Value>>,
    more_anomalies: bool,
    unreadable_tags: bool,
    /// What goes wrong with `(command, profile, region)`; `*` matches anything.
    wrong: Vec<(String, String, String, Answer)>,
    /// Every command, as its arguments.
    ran: Vec<Vec<String>>,
}

impl World {
    fn wrong(&self, command: &str, profile: &str, region: &str) -> Option<Answer> {
        let fits = |want: &str, is: &str| want == "*" || want == is;
        let found = self
            .wrong
            .iter()
            .find(|(c, p, r, _)| fits(c, command) && fits(p, profile) && fits(r, region));
        found.map(|(.., answer)| *answer)
    }
}

#[derive(Default)]
struct Gate {
    shut: Option<Vec<&'static str>>,
    running: usize,
    most: usize,
}

#[derive(Default)]
struct Aws {
    world: Mutex<World>,
    accounts: Mutex<BTreeMap<String, String>>,
    gate: Mutex<Gate>,
    opened: Condvar,
    /// Commands that should not have been run: a test with one fails.
    unexpected: Mutex<Vec<String>>,
}

/// An empty key store: the entries of the other connectors look there.
struct NoKeys;

impl KeychainBackend for NoKeys {
    fn get(&self, _: &str, _: &str) -> Result<Option<Secret>, KeychainError> {
        Ok(None)
    }
    fn exists(&self, _: &str, _: &str) -> Result<bool, KeychainError> {
        Ok(false)
    }
    fn set(&self, _: &str, _: &str, _: &Secret) -> Result<(), KeychainError> {
        unreachable!("AWS stores no token")
    }
    fn delete(&self, _: &str, _: &str) -> Result<(), KeychainError> {
        unreachable!("AWS deletes no token")
    }
}

fn after<'a>(args: &'a [String], name: &str) -> &'a str {
    let at = args.iter().position(|a| a == name).expect(name);
    &args[at + 1]
}

impl CommandRunner for Aws {
    fn run(&self, spec: &CommandSpec) -> std::io::Result<CommandOutput> {
        let words: Vec<&str> = spec.args.iter().take(2).map(String::as_str).collect();
        let command = words.join(" ");
        let allowed = [
            "sts get-caller-identity",
            "cloudwatch describe-alarms",
            "cloudwatch list-tags-for-resource",
            "ce get-anomalies",
        ];
        let no_browser = spec
            .env_set
            .iter()
            .any(|(name, value)| name == "BROWSER" && value.expose() == "/usr/bin/false");
        let own_login = spec.env_remove_prefixes.iter().any(|p| p == "AWS_PROFILE");
        let a_role = spec.args.iter().any(|a| a.contains("assume-role"));
        let expected = spec.program == "aws" && allowed.contains(&command.as_str());
        if !expected || a_role || !no_browser || !own_login {
            let ran = format!("{} {:?}", spec.program, spec.args);
            self.unexpected.lock().unwrap().push(ran);
            return Err(std::io::ErrorKind::PermissionDenied.into());
        }
        let profile = after(&spec.args, "--profile").to_string();
        let region = after(&spec.args, "--region").to_string();
        {
            let mut gate = self.gate.lock().unwrap();
            gate.running += 1;
            gate.most = gate.most.max(gate.running);
            while gate
                .shut
                .as_ref()
                .is_some_and(|words| words.iter().all(|w| spec.args.iter().any(|a| a == w)))
            {
                gate = self.opened.wait(gate).unwrap();
            }
            gate.running -= 1;
        }
        let account = self.accounts.lock().unwrap()[&profile].clone();
        let mut world = self.world.lock().unwrap();
        world.ran.push(spec.args.clone());
        let failed = |stderr: &str| {
            Ok(CommandOutput {
                code: Some(254),
                stdout: Secret::new(String::new()),
                stderr: stderr.into(),
            })
        };
        match world.wrong(&command, &profile, &region) {
            Some(Answer::Silent) => return Err(std::io::ErrorKind::TimedOut.into()),
            Some(Answer::Refused) => {
                return failed("An error occurred (AccessDenied) when calling the operation: no")
            }
            Some(Answer::Expired) => {
                return failed("Error loading SSO Token: Token for x does not exist")
            }
            Some(Answer::Slow) => {
                return failed("An error occurred (Throttling) when calling the operation: no")
            }
            None => {}
        }
        if command == "cloudwatch list-tags-for-resource" {
            match &mut world.tags_left {
                Some(0) => {
                    return failed("An error occurred (Throttling) when calling the operation: no")
                }
                Some(left) => *left -= 1,
                None => {}
            }
        }
        let body = match command.as_str() {
            "sts get-caller-identity" => json!({"Account": account}),
            "cloudwatch describe-alarms" => {
                let found = world.firing.get(&(account, region));
                json!({"MetricAlarms": found.cloned().unwrap_or_default(),
                       "CompositeAlarms": []})
            }
            "cloudwatch list-tags-for-resource" => {
                let tags = world.tags.get(after(&spec.args, "--resource-arn"));
                let tags: Vec<Value> = tags
                    .into_iter()
                    .flatten()
                    .map(|(key, value)| json!({"Key": key, "Value": value}))
                    .collect();
                let mut tags = tags;
                if world.unreadable_tags {
                    tags.push(json!({"Key": "no value"}));
                }
                json!({"Tags": tags})
            }
            _ => {
                let found = world.anomalies.get(&account).cloned().unwrap_or_default();
                match world.more_anomalies {
                    true => json!({"Anomalies": found, "NextPageToken": "next"}),
                    false => json!({"Anomalies": found}),
                }
            }
        };
        Ok(CommandOutput {
            code: Some(0),
            stdout: Secret::new(body.to_string()),
            stderr: String::new(),
        })
    }
}

// ---- The rig ----

/// A profile of the owner's file, which signs in with the `sso-session` `session`.
#[derive(Clone)]
struct Profile {
    name: &'static str,
    account: &'static str,
    session: &'static str,
}

fn profile(name: &'static str, account: &'static str, session: &'static str) -> Profile {
    Profile {
        name,
        account,
        session,
    }
}

fn prod() -> Profile {
    profile("prod", ONE, "work")
}

fn staging() -> Profile {
    profile("staging", TWO, "work")
}

fn lab() -> Profile {
    profile("lab", THREE, "other")
}

/// The owner's AWS configuration with these profiles.
fn write(cfg: &CoreConfig, aws: &Aws, profiles: &[Profile]) {
    let mut file = String::new();
    for p in profiles {
        file.push_str(&format!(
            "[profile {}]\nsso_session = {}\nsso_account_id = {}\nsso_role_name = Reader\n",
            p.name, p.session, p.account
        ));
        let mut accounts = aws.accounts.lock().unwrap();
        accounts.insert(p.name.into(), p.account.into());
    }
    std::fs::write(&cfg.aws_config_file, file).unwrap();
}

fn arn(account: &str, region: &str, name: &str) -> String {
    format!("arn:aws:cloudwatch:{region}:{account}:alarm:{name}")
}

fn id_of(account: &str, region: &str, name: &str) -> String {
    format!("aws:{}", arn(account, region, name))
}

fn cost_id(account: &str, id: &str) -> String {
    format!("aws:cost/{account}/{id}")
}

struct Rig {
    _dir: tempfile::TempDir,
    cfg: CoreConfig,
    store: Arc<Store>,
    aws: Arc<Aws>,
    core: Option<CoreHandle>,
    client: Client,
    clock: Arc<AtomicI64>,
}

impl Drop for Rig {
    fn drop(&mut self) {
        // A command left waiting would keep the test's runtime from ending.
        self.aws.gate.lock().unwrap().shut = None;
        self.aws.opened.notify_all();
        if !std::thread::panicking() {
            assert_eq!(*self.aws.unexpected.lock().unwrap(), [""; 0]);
        }
    }
}

async fn core(cfg: &CoreConfig, store: &Arc<Store>, aws: &Arc<Aws>) -> (CoreHandle, Client) {
    let broker = Broker::new(aws.clone())
        .with_platform(Platform::MacOs)
        .with_keychain(Arc::new(NoKeys));
    let broker = Arc::new(broker);
    let http = Arc::new(FakeHttp::new(|_| panic!("no HTTP here")));
    let core = app::start(cfg.clone(), store.clone(), broker, http)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let client = Client::connect(&cfg.socket_path).await;
    (core, client)
}

/// Core with `aws` connected, the tag set, and the profiles asked about both kinds. The loop
/// does not look again by itself for an hour: a test runs the rounds.
async fn rig_with(profiles: &[Profile], regions: &[&str], every: Duration) -> Rig {
    let dir = private_tempdir();
    let root = dir.path().to_path_buf();
    std::fs::create_dir_all(root.join("home")).unwrap();
    let mut cfg = config(&root);
    let clock = Arc::new(AtomicI64::new(0));
    cfg.clock_ahead = clock.clone();
    cfg.aws_round_every = Some(every);
    std::fs::create_dir_all(&cfg.data_dir).unwrap();
    let store = Arc::new(Store::open(cfg.db_path()).unwrap());
    let aws = Arc::new(Aws::default());
    std::fs::create_dir_all(cfg.aws_config_file.parent().unwrap()).unwrap();
    write(&cfg, &aws, profiles);
    // Core starts as one that is connected already. Connecting here would wake the loop, which
    // asks the day's cost question before a test can.
    std::fs::write(
        cfg.data_dir.join("aws.json"),
        r#"{"connected": true, "worked_at": "2026-12-25T00:00:00Z"}"#,
    )
    .unwrap();
    let mut settings = Settings {
        enabled_sources: vec![SourceKind::Aws],
        ..Settings::default()
    };
    settings.aws.regions = regions.iter().map(|r| r.to_string()).collect();
    settings.aws.tag_key = "switchyard".into();
    store.put_settings(&settings).unwrap();
    let (core, client) = core(&cfg, &store, &aws).await;
    let rig = Rig {
        _dir: dir,
        cfg,
        store,
        aws,
        core: Some(core),
        client,
        clock,
    };
    rig.world().ran.clear();
    rig
}

async fn rig(profiles: &[Profile], regions: &[&str]) -> Rig {
    rig_with(profiles, regions, Duration::from_secs(3600)).await
}

async fn until(what: &str, mut done: impl FnMut() -> bool) {
    let end = tokio::time::Instant::now() + PATIENCE;
    while !done() {
        assert!(tokio::time::Instant::now() < end, "timed out: {what}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

impl Rig {
    fn engine(&self) -> Arc<Engine> {
        self.core.as_ref().unwrap().engine.clone()
    }

    fn set(&self, change: impl FnOnce(&mut Settings)) {
        let mut settings = self.store.get_settings().unwrap().unwrap_or_default();
        change(&mut settings);
        self.store.put_settings(&settings).unwrap();
    }

    fn now(&self) -> DateTime<Utc> {
        Utc::now() + TimeDelta::seconds(self.clock.load(Ordering::SeqCst))
    }

    fn later(&self, seconds: i64) {
        self.clock.fetch_add(seconds, Ordering::SeqCst);
    }

    async fn restart(&mut self) {
        self.core.take().unwrap().stop().await;
        let (core, client) = core(&self.cfg, &self.store, &self.aws).await;
        self.core = Some(core);
        self.client = client;
    }

    async fn ok(&mut self, method: &str, params: Value) -> Value {
        let answer = self.client.call(1, method, params).await;
        assert!(answer.get("error").is_none(), "{method}: {answer}");
        answer["result"].clone()
    }

    async fn alarms(&self) {
        self.engine().aws_alarm_round().await;
    }

    async fn costs(&self) {
        self.engine().aws_cost_round().await;
    }

    async fn listed(&mut self) -> Vec<String> {
        let items = self.ok("inbox.list", json!({})).await;
        let items: Vec<SourceItem> = serde_json::from_value(items).unwrap();
        let mut ids: Vec<String> = items.into_iter().map(|i| i.id).collect();
        ids.sort();
        ids
    }

    fn item(&self, id: &str) -> SourceItem {
        self.store.get_source_item(id).unwrap().expect(id)
    }

    fn chip(&self, id: &str) -> String {
        self.item(id).detail.unwrap().chips[0].text.clone()
    }

    fn world(&self) -> std::sync::MutexGuard<'_, World> {
        self.aws.world.lock().unwrap()
    }

    /// An alarm that has fired for `age` seconds, with the tag.
    fn fire(&self, account: &str, region: &str, name: &str, age: i64) {
        let since = self.now() - TimeDelta::seconds(age);
        self.fire_at(account, region, name, Some(since));
        self.tag(account, region, name, &[("switchyard", "")]);
    }

    fn fire_at(&self, account: &str, region: &str, name: &str, since: Option<DateTime<Utc>>) {
        let mut alarm = json!({
            "AlarmName": name,
            "AlarmArn": arn(account, region, name),
            "StateValue": "ALARM",
            "StateReason": "Threshold crossed",
        });
        if let Some(since) = since {
            let since = since.to_rfc3339_opts(SecondsFormat::Millis, true);
            alarm["StateTransitionedTimestamp"] = since.into();
        }
        let key = (account.to_string(), region.to_string());
        let mut world = self.world();
        let all = world.firing.entry(key).or_default();
        all.retain(|a| a["AlarmName"] != name);
        all.push(alarm);
    }

    fn quiet(&self, account: &str, region: &str, name: &str) {
        let key = (account.to_string(), region.to_string());
        let mut world = self.world();
        let all = world.firing.entry(key).or_default();
        all.retain(|a| a["AlarmName"] != name);
    }

    fn tag(&self, account: &str, region: &str, name: &str, tags: &[(&str, &str)]) {
        let tags = tags.iter().map(|(k, v)| (k.to_string(), v.to_string()));
        let tags = tags.collect();
        self.world().tags.insert(arn(account, region, name), tags);
    }

    fn wrong(&self, command: &str, profile: &str, region: &str, answer: Answer) {
        let entry = (command.into(), profile.into(), region.into(), answer);
        self.world().wrong.push(entry);
    }

    fn right(&self) {
        self.world().wrong.clear();
    }

    /// The commands run since the last call, as `command profile region`.
    fn ran(&self) -> Vec<String> {
        let ran = std::mem::take(&mut self.world().ran);
        ran.iter()
            .map(|args| {
                format!(
                    "{} {} {}",
                    args[1],
                    after(args, "--profile"),
                    after(args, "--region")
                )
            })
            .collect()
    }

    fn count(&self, command: &str) -> usize {
        let world = self.world();
        world.ran.iter().filter(|a| a[1] == command).count()
    }

    /// Holds the commands that have all of these arguments until `release`.
    fn hold(&self, words: &[&'static str]) {
        self.aws.gate.lock().unwrap().shut = Some(words.to_vec());
    }

    fn release(&self) {
        self.aws.gate.lock().unwrap().shut = None;
        self.aws.opened.notify_all();
    }

    async fn held(&self, commands: usize) {
        let gate = || self.aws.gate.lock().unwrap().running >= commands;
        until("held commands", gate).await;
    }

    fn write(&self, profiles: &[Profile]) {
        write(&self.cfg, &self.aws, profiles);
    }

    async fn entry(&mut self) -> Value {
        let list = self.ok("connectors.list", json!({})).await;
        let entries = list.as_array().unwrap();
        entries.iter().find(|e| e["name"] == "aws").unwrap().clone()
    }

    async fn card(&mut self) -> Value {
        self.ok("aws.profiles", json!({})).await
    }

    /// What the card says of a profile.
    async fn said_of(&mut self, name: &str) -> Value {
        let card = self.card().await;
        let profiles = card["profiles"].as_array().unwrap();
        profiles.iter().find(|p| p["name"] == name).unwrap().clone()
    }

    async fn save(&mut self, change: impl FnOnce(&mut Settings)) {
        let mut settings = self.store.get_settings().unwrap().unwrap();
        change(&mut settings);
        self.ok("settings.save", json!({"settings": settings}))
            .await;
    }

    async fn watch(&self) -> Client {
        let mut watcher = Client::connect(&self.cfg.socket_path).await;
        watcher.call(1, "events.subscribe", Value::Null).await;
        watcher
    }

    /// The events since the last call. They come in the order they were told, so deleting a
    /// template that is none marks the end.
    async fn events(&mut self, watcher: &mut Client) -> Vec<Value> {
        self.ok("templates.delete", json!({"id": "nobody"})).await;
        let mut events = Vec::new();
        loop {
            let line = watcher.recv().await.expect("the marker comes");
            if line["params"]["type"] == "templates_changed" {
                return events;
            }
            events.push(line["params"].clone());
        }
    }

    /// An anomaly of `impact` dollars that changed `days_ago`.
    fn anomaly(&self, account: &str, id: &str, impact: f64, days_ago: i64) {
        let day = (self.now() - TimeDelta::days(days_ago)).format("%Y-%m-%d");
        let anomaly = json!({
            "AnomalyId": id,
            "AnomalyStartDate": format!("{day}T00:00:00Z"),
            "AnomalyEndDate": format!("{day}T00:00:00Z"),
            "Impact": {"TotalImpact": impact},
            "RootCauses": [{"Service": "Amazon EC2", "LinkedAccount": account}],
        });
        let mut world = self.world();
        let all = world.anomalies.entry(account.into()).or_default();
        all.retain(|a| a["AnomalyId"] != id);
        all.push(anomaly);
    }

    async fn agent_on(&mut self, item: &str) -> String {
        let session = self
            .ok(
                "sessions.create",
                json!({"name": "look", "agent": "claude",
                       "workspace": {"kind": "scratch"}, "source_item_id": item}),
            )
            .await;
        session["id"].as_str().unwrap().to_string()
    }

    fn end_session(&self, id: &str) {
        let mut session = self.store.get_session(id).unwrap().unwrap();
        session.ended_at = Some(self.now());
        self.store.upsert_session(&session).unwrap();
    }

    fn database(&self, sql: &str) {
        let db = rusqlite::Connection::open(self.cfg.db_path()).unwrap();
        db.busy_timeout(Duration::from_secs(5)).unwrap();
        db.execute_batch(sql).unwrap();
    }
}

// ---- Alarms ----

#[tokio::test]
async fn only_alarms_with_the_tag_are_listed() {
    let mut rig = rig(&[prod()], &[WEST]).await;
    rig.fire(ONE, WEST, "tagged", 600);
    rig.fire(ONE, WEST, "other-tag", 600);
    rig.tag(ONE, WEST, "other-tag", &[("team", "x")]);
    rig.fire(ONE, WEST, "other-case", 600);
    rig.tag(ONE, WEST, "other-case", &[("Switchyard", "")]);

    rig.set(|s| s.aws.tag_key = String::new());
    rig.alarms().await;
    assert_eq!(rig.ran(), [""; 0], "without a tag nothing is asked");

    rig.set(|s| s.aws.tag_key = "switchyard".into());
    rig.alarms().await;
    assert_eq!(rig.listed().await, [id_of(ONE, WEST, "tagged")]);
    let item = rig.item(&id_of(ONE, WEST, "tagged"));
    assert!(!item.seen);
    assert!(item.body.starts_with("prod · "), "{}", item.body);

    rig.set(|s| s.aws.tag_value = "yes".into());
    rig.alarms().await;
    assert_eq!(rig.listed().await, [""; 0]);
}

#[tokio::test]
async fn an_alarm_of_less_than_two_minutes_waits() {
    let mut rig = rig(&[prod()], &[WEST]).await;
    rig.fire(ONE, WEST, "young", 30);
    // AWS did not say since when.
    rig.fire_at(ONE, WEST, "timeless", None);
    rig.tag(ONE, WEST, "timeless", &[("switchyard", "")]);
    rig.alarms().await;
    assert_eq!(rig.listed().await, [""; 0]);
    assert_eq!(rig.count("list-tags-for-resource"), 0);
    rig.later(91);
    rig.alarms().await;
    assert_eq!(rig.listed().await, [id_of(ONE, WEST, "young")]);
    rig.later(30);
    rig.alarms().await;
    assert_eq!(rig.listed().await.len(), 2);
}

#[tokio::test]
async fn an_alarm_goes_when_it_is_ok_untagged_or_deleted() {
    let mut rig = rig(&[prod()], &[WEST]).await;
    for name in ["ok", "untagged", "stays"] {
        rig.fire(ONE, WEST, name, 600);
    }
    rig.alarms().await;
    assert_eq!(rig.listed().await.len(), 3);
    // Deleted and OK look the same: not among the firing ones.
    rig.quiet(ONE, WEST, "ok");
    rig.tag(ONE, WEST, "untagged", &[]);
    rig.alarms().await;
    assert_eq!(rig.listed().await, [id_of(ONE, WEST, "stays")]);
}

#[tokio::test]
async fn what_could_not_be_asked_settles_nothing() {
    let mut rig = rig(&[prod(), staging(), lab()], &[WEST, CENTRAL]).await;
    rig.fire(ONE, WEST, "refused", 600);
    rig.fire(ONE, CENTRAL, "a", 600);
    rig.fire(TWO, WEST, "silent", 600);
    rig.fire(TWO, CENTRAL, "b", 600);
    rig.fire(THREE, WEST, "expired", 600);
    rig.fire(THREE, CENTRAL, "expired-too", 600);
    rig.alarms().await;
    assert_eq!(rig.listed().await.len(), 6);
    for (account, region, name) in [
        (ONE, WEST, "refused"),
        (ONE, CENTRAL, "a"),
        (TWO, WEST, "silent"),
        (TWO, CENTRAL, "b"),
        (THREE, WEST, "expired"),
        (THREE, CENTRAL, "expired-too"),
    ] {
        rig.quiet(account, region, name);
    }
    rig.wrong("*", "prod", WEST, Answer::Refused);
    rig.wrong("*", "staging", WEST, Answer::Silent);
    rig.wrong("*", "lab", "*", Answer::Expired);
    rig.alarms().await;
    let mut kept = vec![
        id_of(ONE, WEST, "refused"),
        id_of(TWO, WEST, "silent"),
        id_of(THREE, WEST, "expired"),
        id_of(THREE, CENTRAL, "expired-too"),
    ];
    kept.sort();
    assert_eq!(rig.listed().await, kept);
    let command = rig.said_of("lab").await["command"].clone();
    assert_eq!(command, "aws sso login --profile lab");
    assert_eq!(
        rig.said_of("prod").await["problem"],
        "The permission cloudwatch:DescribeAlarms is missing."
    );
    assert_eq!(rig.entry().await["state"], "connected");
}

#[tokio::test]
async fn an_answer_that_is_not_whole_settles_nothing() {
    let mut rig = rig(&[prod()], &[WEST]).await;
    rig.fire(ONE, WEST, "gone", 600);
    rig.fire(ONE, WEST, "kept", 600);
    rig.anomaly(ONE, "old", 10.0, 1);
    rig.alarms().await;
    rig.costs().await;
    assert_eq!(rig.listed().await.len(), 3);
    rig.quiet(ONE, WEST, "gone");
    // Rows that cannot be read: an alarm without an ARN, a tag without a value, an anomaly
    // without an amount.
    let key = (ONE.to_string(), WEST.to_string());
    let broken = json!({"AlarmName": "no ARN"});
    rig.world().firing.get_mut(&key).unwrap().push(broken);
    rig.tag(ONE, WEST, "kept", &[]);
    rig.world().unreadable_tags = true;
    rig.world().anomalies.insert(
        ONE.into(),
        vec![json!({"AnomalyId": "no amount", "AnomalyStartDate": "2026-12-01"})],
    );
    rig.later(8 * DAY);
    rig.alarms().await;
    rig.costs().await;
    assert_eq!(rig.listed().await.len(), 3);
}

#[tokio::test]
async fn a_refusal_is_an_answer_and_slowing_down_is_none() {
    let mut rig = rig(&[prod()], &[WEST]).await;
    rig.wrong("*", "*", "*", Answer::Refused);
    rig.alarms().await;
    assert_eq!(rig.entry().await["state"], "connected");
    rig.right();
    rig.wrong("*", "*", "*", Answer::Slow);
    for _ in 0..3 {
        rig.alarms().await;
    }
    let entry = rig.entry().await;
    assert_eq!(entry["state"], "unreachable", "{entry}");
    assert_eq!(entry["problem"], "AWS asked to slow down.");
    // A cost question without an answer says nothing about what the profile may do.
    rig.right();
    rig.alarms().await;
    rig.wrong("ce get-anomalies", "*", "*", Answer::Silent);
    rig.costs().await;
    assert_eq!(rig.said_of("prod").await["problem"], NO_COST_ANSWER);
}

#[tokio::test]
async fn three_silent_rounds_say_that_aws_cannot_be_reached() {
    let mut rig = rig(&[prod()], &[WEST]).await;
    rig.wrong("*", "*", "*", Answer::Silent);
    rig.alarms().await;
    rig.alarms().await;
    assert_eq!(rig.entry().await["state"], "connected");
    rig.alarms().await;
    let entry = rig.entry().await;
    assert_eq!(entry["state"], "unreachable", "{entry}");
    assert_eq!(entry["problem"], "AWS does not answer.");
    rig.right();
    rig.alarms().await;
    assert_eq!(rig.entry().await["state"], "connected");
}

#[tokio::test]
async fn one_notice_for_each_expired_login() {
    let mut rig = rig(&[prod(), staging(), lab()], &[WEST, CENTRAL]).await;
    let mut watcher = rig.watch().await;
    let notices = |events: Vec<Value>| {
        let events = events.iter();
        events
            .filter(|e| e["data"]["kind"] == "connector_refused")
            .count()
    };
    rig.wrong("*", "prod", "*", Answer::Expired);
    rig.wrong("*", "staging", "*", Answer::Expired);
    for _ in 0..3 {
        rig.alarms().await;
        rig.costs().await;
    }
    assert_eq!(notices(rig.events(&mut watcher).await), 1);
    rig.right();
    rig.alarms().await;
    rig.wrong("*", "prod", "*", Answer::Expired);
    rig.wrong("*", "staging", "*", Answer::Expired);
    rig.wrong("*", "lab", "*", Answer::Expired);
    rig.alarms().await;
    rig.alarms().await;
    assert_eq!(notices(rig.events(&mut watcher).await), 2);
}

#[tokio::test]
async fn a_change_is_told_to_the_apps_once() {
    let mut rig = rig(&[prod()], &[WEST]).await;
    rig.alarms().await;
    rig.card().await;
    let mut watcher = rig.watch().await;
    let changes = |events: Vec<Value>| {
        let events = events.iter();
        events.filter(|e| e["type"] == "connectors_changed").count()
    };
    rig.write(&[prod(), staging()]);
    rig.alarms().await;
    assert_eq!(changes(rig.events(&mut watcher).await), 1, "the file");
    // Stored without a word to the loop, which would ask by itself.
    rig.set(|s| s.aws.cost_profiles = vec!["prod".into()]);
    rig.alarms().await;
    rig.events(&mut watcher).await;
    rig.costs().await;
    assert_eq!(changes(rig.events(&mut watcher).await), 1, "the next check");
}

#[tokio::test]
async fn a_refused_tag_question_settles_nothing() {
    let mut rig = rig(&[prod()], &[WEST]).await;
    rig.fire(ONE, WEST, "a", 600);
    rig.alarms().await;
    rig.wrong(
        "cloudwatch list-tags-for-resource",
        "*",
        "*",
        Answer::Refused,
    );
    rig.alarms().await;
    assert_eq!(rig.listed().await, [id_of(ONE, WEST, "a")]);
}

#[tokio::test]
async fn the_tags_of_listed_alarms_are_read_every_round_and_others_hourly() {
    let rig = rig(&[prod()], &[WEST]).await;
    rig.fire(ONE, WEST, "listed", 600);
    rig.fire(ONE, WEST, "other", 600);
    rig.tag(ONE, WEST, "other", &[]);
    rig.alarms().await;
    assert_eq!(rig.count("list-tags-for-resource"), 2);
    rig.ran();
    rig.later(120);
    rig.alarms().await;
    assert_eq!(rig.count("list-tags-for-resource"), 1);
    rig.ran();
    rig.later(3600);
    rig.alarms().await;
    assert_eq!(rig.count("list-tags-for-resource"), 2);
}

#[tokio::test]
async fn an_alarm_that_fires_again_is_new() {
    let mut rig = rig(&[prod()], &[WEST]).await;
    let ids: Vec<String> = ["dismissed", "running", "over"]
        .map(|name| id_of(ONE, WEST, name))
        .into();
    for name in ["dismissed", "running", "over"] {
        rig.fire(ONE, WEST, name, 600);
    }
    rig.alarms().await;
    rig.ok("inbox.dismiss", json!({"id": ids[0]})).await;
    let running = rig.agent_on(&ids[1]).await;
    let over = rig.agent_on(&ids[2]).await;
    rig.end_session(&over);
    for name in ["dismissed", "running", "over"] {
        rig.quiet(ONE, WEST, name);
    }
    rig.alarms().await;
    rig.later(3600);
    for name in ["dismissed", "running", "over"] {
        rig.store
            .set_source_item_flags(&id_of(ONE, WEST, name), Some(true), None)
            .unwrap();
        rig.fire(ONE, WEST, name, 600);
    }
    rig.alarms().await;
    for id in &ids {
        let item = rig.item(id);
        assert!(!item.seen && !item.dismissed, "{id}");
        assert_eq!(rig.chip(id), "Alarm");
    }
    assert_eq!(rig.item(&ids[1]).session_id, Some(running));
    assert_eq!(rig.item(&ids[2]).session_id, None);
    assert_eq!(rig.listed().await.len(), 3);
}

#[tokio::test]
async fn an_alarm_that_fired_again_between_two_rounds_is_new() {
    let rig = rig(&[prod()], &[WEST]).await;
    let id = id_of(ONE, WEST, "a");
    rig.fire(ONE, WEST, "a", 600);
    rig.alarms().await;
    rig.store
        .set_source_item_flags(&id, Some(true), None)
        .unwrap();
    rig.alarms().await;
    assert!(rig.item(&id).seen, "the same firing is no news");
    rig.later(900);
    rig.fire(ONE, WEST, "a", 300);
    rig.alarms().await;
    assert!(!rig.item(&id).seen);
}

#[tokio::test]
async fn an_item_with_an_agent_stays_and_says_ok_again() {
    let mut rig = rig(&[prod()], &[WEST]).await;
    let id = id_of(ONE, WEST, "a");
    rig.fire(ONE, WEST, "a", 600);
    rig.alarms().await;
    let session = rig.agent_on(&id).await;
    rig.quiet(ONE, WEST, "a");
    rig.alarms().await;
    assert_eq!(rig.listed().await, std::slice::from_ref(&id));
    assert_eq!(rig.chip(&id), "OK again");
    // The agent's brief is made from these.
    let facts = rig.item(&id).detail.unwrap().facts;
    let labels: Vec<&str> = facts.iter().map(|f| f.label.as_str()).collect();
    assert_eq!(labels, ["Account", "Region", "Since"]);
    rig.store.unlink_session(&id).unwrap();
    assert_eq!(
        rig.listed().await,
        [""; 0],
        "{session} was all that kept it"
    );
}

#[tokio::test]
async fn a_profile_switched_off_or_removed_hides_its_items() {
    let mut rig = rig(&[prod(), staging()], &[WEST]).await;
    rig.fire(ONE, WEST, "a", 600);
    rig.fire(TWO, WEST, "b", 600);
    rig.anomaly(TWO, "c", 40.0, 1);
    rig.alarms().await;
    rig.costs().await;
    assert_eq!(rig.listed().await.len(), 3);
    rig.write(&[prod()]);
    rig.alarms().await;
    assert_eq!(rig.listed().await, [id_of(ONE, WEST, "a")]);
    rig.write(&[prod(), staging()]);
    assert_eq!(rig.listed().await.len(), 3);
    let off = |on| {
        move |s: &mut Settings| {
            let choice = json!({"name": "staging", "on": on});
            s.aws.profiles = vec![serde_json::from_value(choice).unwrap()];
        }
    };
    rig.save(off(false)).await;
    assert_eq!(rig.listed().await, [id_of(ONE, WEST, "a")]);
    rig.save(off(true)).await;
    assert_eq!(rig.listed().await.len(), 3);
    // What nothing asks about any more could never be settled.
    rig.save(|s| s.aws.regions = vec![CENTRAL.into()]).await;
    assert_eq!(rig.listed().await, [cost_id(TWO, "c")]);
    rig.save(|s| s.aws.cost_profiles = vec!["prod".into()])
        .await;
    assert_eq!(rig.listed().await, [""; 0]);
}

#[tokio::test]
async fn an_expired_login_is_tried_with_one_profile_a_round() {
    let mut rig = rig(&[prod(), staging()], &[WEST, CENTRAL]).await;
    rig.fire(ONE, WEST, "a", 600);
    rig.alarms().await;
    rig.ran();
    rig.wrong("*", "*", "*", Answer::Expired);
    rig.alarms().await;
    rig.ran();
    let mut probes = Vec::new();
    for _ in 0..2 {
        rig.alarms().await;
        let ran = rig.ran();
        assert_eq!(ran.len(), 1, "{ran:?}");
        probes.extend(ran);
    }
    assert_ne!(probes[0], probes[1], "not always the same profile");
    assert!(probes[0].starts_with("get-caller-identity "), "{probes:?}");
    assert_eq!(rig.listed().await, [id_of(ONE, WEST, "a")]);
    rig.right();
    rig.alarms().await;
    assert_eq!(rig.count("describe-alarms"), 4, "asked in the same round");
    assert!(rig.said_of("prod").await.get("command").is_none());
}

#[tokio::test]
async fn at_most_four_commands_run_at_once_and_rounds_never_overlap() {
    let mut rig = rig(&[prod(), staging(), lab()], &[WEST, CENTRAL]).await;
    rig.hold(&[]);
    let engine = rig.engine();
    let first = tokio::spawn(async move { engine.aws_alarm_round().await });
    rig.held(3).await;
    let engine = rig.engine();
    let second = tokio::spawn(async move { engine.aws_alarm_round().await });
    let engine = rig.engine();
    let costs = tokio::spawn(async move { engine.aws_cost_round().await });
    rig.held(4).await;
    rig.client.send(7, "inbox.refresh", json!({})).await;
    // Time for a fifth command or a second round to show.
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(rig.aws.gate.lock().unwrap().running, 4);
    assert!(!second.is_finished(), "it waits for the one that runs");
    rig.release();
    first.await.unwrap();
    second.await.unwrap();
    costs.await.unwrap();
    assert!(rig.client.recv().await.unwrap()["error"].is_null());
    assert_eq!(rig.count("describe-alarms"), 6, "one round");
    assert_eq!(rig.aws.gate.lock().unwrap().most, 4);
}

#[tokio::test]
async fn a_round_starts_soon_after_the_settings_change() {
    let mut rig = rig(&[prod()], &[WEST]).await;
    rig.set(|s| s.aws.tag_key = String::new());
    rig.fire(ONE, WEST, "a", 600);
    rig.save(|s| s.aws.tag_key = "switchyard".into()).await;
    until("the item", || {
        !rig.store.list_source_items().unwrap().is_empty()
    })
    .await;
}

#[tokio::test]
async fn the_loop_works_only_while_aws_is_connected() {
    let mut rig = rig_with(&[prod()], &[WEST], Duration::from_millis(30)).await;
    until("rounds", || rig.count("describe-alarms") >= 3).await;
    rig.ok("connectors.disconnect", json!({"name": "aws"}))
        .await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(
        rig.count("get-anomalies") <= 1,
        "rounds do not ask costs again"
    );
    rig.ran();
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(rig.ran(), [""; 0]);
    rig.ok("connectors.connect", json!({"name": "aws"})).await;
    rig.ran();
    until("rounds again", || rig.count("describe-alarms") >= 3).await;
    assert_eq!(rig.count("get-anomalies"), 0);
}

// ---- Costs ----

const DAY: i64 = 86_400;

#[tokio::test]
async fn costs_are_asked_once_a_day() {
    let mut rig = rig(&[prod(), staging()], &[WEST]).await;
    rig.ok("inbox.refresh", json!({})).await;
    assert_eq!(rig.count("get-anomalies"), 0, "Refresh asks no costs");
    rig.wrong("ce get-anomalies", "prod", "*", Answer::Refused);
    rig.wrong("ce get-anomalies", "staging", "*", Answer::Silent);
    // Two at once, as two loops would.
    let (one, two) = (rig.engine(), rig.engine());
    tokio::join!(one.aws_cost_round(), two.aws_cost_round());
    assert_eq!(rig.count("get-anomalies"), 2);
    assert_eq!(
        rig.said_of("prod").await["problem"],
        "The permission ce:GetAnomalies is missing."
    );
    rig.right();
    rig.restart().await;
    rig.costs().await;
    for _ in 0..10 {
        rig.ok("inbox.refresh", json!({})).await;
    }
    rig.set(|s| s.aws.cost_min_usd = 1.0);
    rig.costs().await;
    rig.later(DAY - 60);
    rig.costs().await;
    assert_eq!(rig.count("get-anomalies"), 2);
    rig.later(60);
    rig.costs().await;
    rig.costs().await;
    assert_eq!(rig.count("get-anomalies"), 4);
}

#[tokio::test]
async fn one_account_is_asked_once_however_its_profile_is_named() {
    let mut rig = rig(&[prod()], &[WEST]).await;
    rig.costs().await;
    let asked = rig.store.cost_asked_at(ONE).unwrap().unwrap();
    rig.write(&[profile("prod-admin", ONE, "work"), prod()]);
    rig.save(|s| {
        s.aws.cost_profiles = vec!["prod-admin".into()];
        let choice = json!({"name": "prod-admin", "on": true});
        s.aws.profiles = vec![serde_json::from_value(choice).unwrap()];
    })
    .await;
    rig.costs().await;
    assert_eq!(rig.count("get-anomalies"), 1);
    let next = rig.card().await["next_cost_check"].clone();
    let next: DateTime<Utc> = serde_json::from_value(next).unwrap();
    assert_eq!(next, asked + TimeDelta::hours(24));
}

#[tokio::test]
async fn nothing_is_asked_when_the_time_cannot_be_stored_or_read() {
    let rig = rig(&[prod()], &[WEST]).await;
    rig.database(
        "CREATE TRIGGER no_write BEFORE INSERT ON cost_questions
         BEGIN SELECT RAISE(ABORT, 'full'); END;",
    );
    rig.costs().await;
    assert_eq!(rig.count("get-anomalies"), 0);
    rig.database("DROP TRIGGER no_write; INSERT INTO cost_questions VALUES ('prod', 'garbage');");
    rig.costs().await;
    assert_eq!(rig.count("get-anomalies"), 0);
    rig.database("DELETE FROM cost_questions;");
    rig.costs().await;
    assert_eq!(rig.count("get-anomalies"), 1);
}

#[tokio::test]
async fn an_expired_login_uses_up_no_cost_question() {
    let rig = rig(&[prod(), staging()], &[WEST]).await;
    rig.wrong("*", "*", "*", Answer::Expired);
    rig.costs().await;
    assert_eq!(rig.ran().len(), 1, "one profile of the login");
    // Known to be expired: the alarm round is the one that tries it.
    rig.costs().await;
    assert_eq!(rig.ran(), [""; 0]);
    assert_eq!(rig.store.cost_asked_at(ONE).unwrap(), None);
    rig.right();
    rig.alarms().await;
    rig.costs().await;
    assert_eq!(rig.count("get-anomalies"), 2);
}

#[tokio::test]
async fn without_alarms_the_cost_round_tries_an_expired_login_itself() {
    let rig = rig(&[prod()], &[WEST]).await;
    rig.set(|s| s.aws.alarms = false);
    rig.wrong("*", "*", "*", Answer::Expired);
    rig.costs().await;
    rig.right();
    rig.costs().await;
    assert_eq!(rig.count("get-anomalies"), 1);
}

#[tokio::test]
async fn costs_off_or_aws_off_asks_nothing() {
    let rig = rig(&[prod()], &[WEST]).await;
    rig.set(|s| s.aws.costs = false);
    rig.costs().await;
    rig.set(|s| {
        s.aws.costs = true;
        s.enabled_sources = Vec::new();
    });
    rig.costs().await;
    rig.alarms().await;
    assert_eq!(rig.ran(), [""; 0]);
}

#[tokio::test]
async fn the_amount_decides_what_is_shown_without_a_question() {
    let mut rig = rig(&[prod()], &[WEST]).await;
    rig.anomaly(ONE, "edge", 5.0, 1);
    rig.anomaly(ONE, "small", 4.99, 1);
    rig.anomaly(ONE, "big", 40.0, 1);
    rig.costs().await;
    let (edge, small, big) = (
        cost_id(ONE, "edge"),
        cost_id(ONE, "small"),
        cost_id(ONE, "big"),
    );
    assert_eq!(rig.listed().await, [big.clone(), edge.clone()]);
    rig.ran();
    let save = async |rig: &mut Rig, amount: f64| {
        let mut settings = rig.store.get_settings().unwrap().unwrap();
        settings.aws.cost_min_usd = amount;
        settings.aws.costs = true;
        let params = serde_json::to_value(&settings).unwrap();
        rig.ok("settings.save", json!({"settings": params})).await;
    };
    save(&mut rig, 0.0).await;
    assert_eq!(rig.listed().await, [big.clone(), edge.clone(), small]);
    save(&mut rig, 100.0).await;
    assert_eq!(rig.listed().await, [""; 0]);
    save(&mut rig, 5.0).await;
    rig.agent_on(&edge).await;
    save(&mut rig, 100.0).await;
    assert_eq!(rig.listed().await, [edge]);
    assert_eq!(rig.count("get-anomalies"), 0);
}

#[tokio::test]
async fn a_cost_is_new_again_when_it_doubled() {
    let mut rig = rig(&[prod()], &[WEST]).await;
    for id in ["seen", "dismissed", "less"] {
        rig.anomaly(ONE, id, 10.0, 1);
    }
    rig.costs().await;
    let id = |name| cost_id(ONE, name);
    rig.ok("inbox.open", json!({"id": id("seen")})).await;
    rig.ok("inbox.dismiss", json!({"id": id("dismissed")}))
        .await;
    rig.ok("inbox.open", json!({"id": id("less")})).await;

    // Little by little: what counts is what the owner last saw.
    rig.later(DAY);
    rig.anomaly(ONE, "seen", 15.0, 1);
    rig.anomaly(ONE, "dismissed", 15.0, 1);
    rig.anomaly(ONE, "less", 19.0, 1);
    rig.costs().await;
    assert!(rig.item(&id("seen")).seen);
    assert!(rig.item(&id("dismissed")).dismissed);
    assert_eq!(rig.chip(&id("seen")), "$15.00");

    rig.later(DAY);
    rig.anomaly(ONE, "seen", 20.0, 1);
    rig.anomaly(ONE, "dismissed", 20.0, 1);
    rig.costs().await;
    for name in ["seen", "dismissed"] {
        let item = rig.item(&id(name));
        assert!(!item.seen && !item.dismissed, "{name}");
    }
    assert!(rig.item(&id("less")).seen);
}

#[tokio::test]
async fn a_cost_goes_after_seven_days_only_if_aws_answered_since() {
    let mut rig = rig(&[prod()], &[WEST]).await;
    rig.anomaly(ONE, "a", 10.0, 1);
    rig.costs().await;
    let id = cost_id(ONE, "a");
    rig.world().anomalies.clear();
    rig.later(DAY);
    rig.costs().await;
    assert_eq!(
        rig.listed().await,
        std::slice::from_ref(&id),
        "not seven days yet"
    );
    rig.later(7 * DAY);
    rig.wrong("ce get-anomalies", "*", "*", Answer::Silent);
    rig.costs().await;
    assert_eq!(rig.listed().await, std::slice::from_ref(&id));
    rig.right();
    // An answer that is not whole removes nothing either.
    rig.world().more_anomalies = true;
    rig.later(DAY);
    rig.costs().await;
    assert_eq!(rig.listed().await, std::slice::from_ref(&id));
    rig.world().more_anomalies = false;
    rig.later(DAY);
    rig.costs().await;
    assert_eq!(rig.listed().await, [""; 0]);
    assert!(rig.store.anomalies().unwrap().is_empty());
}

#[tokio::test]
async fn no_command_assumes_a_role() {
    let rig = rig(&[prod()], &[WEST]).await;
    rig.fire(ONE, WEST, "a", 600);
    rig.anomaly(ONE, "b", 10.0, 1);
    rig.alarms().await;
    rig.costs().await;
    // The stand-in refuses a role, and any other command, in every test of this file.
    let asked: BTreeSet<String> = rig
        .ran()
        .iter()
        .map(|c| c.split(' ').next().unwrap().to_string())
        .collect();
    assert_eq!(
        asked.into_iter().collect::<Vec<_>>(),
        [
            "describe-alarms",
            "get-anomalies",
            "get-caller-identity",
            "list-tags-for-resource"
        ]
    );
}

// ---- A clock that was wrong ----

#[tokio::test]
async fn a_time_in_the_future_or_unreadable_is_set_to_now_and_asked_a_day_later() {
    let rig = rig(&[prod()], &[WEST]).await;
    rig.later(30 * DAY);
    rig.costs().await;
    // The clock is corrected.
    rig.later(-30 * DAY);
    rig.costs().await;
    assert_eq!(rig.count("get-anomalies"), 1);
    rig.later(DAY - 60);
    rig.costs().await;
    assert_eq!(rig.count("get-anomalies"), 1);
    rig.later(60);
    rig.costs().await;
    assert_eq!(
        rig.count("get-anomalies"),
        2,
        "a day after it was corrected"
    );
    rig.database("UPDATE cost_questions SET asked_at = 'garbage';");
    rig.costs().await;
    assert_eq!(rig.count("get-anomalies"), 2);
    rig.later(DAY);
    rig.costs().await;
    assert_eq!(rig.count("get-anomalies"), 3);
}

// ---- What changes while a round runs ----

/// A cost round held at the identity of the second profile, then changed.
async fn costs_changed_between_two_profiles(change: impl AsyncFnOnce(&mut Rig)) {
    let mut rig = rig(&[prod(), lab()], &[WEST]).await;
    rig.hold(&["get-caller-identity", "lab"]);
    let engine = rig.engine();
    let round = tokio::spawn(async move { engine.aws_cost_round().await });
    rig.held(1).await;
    change(&mut rig).await;
    rig.release();
    round.await.unwrap();
    assert_eq!(rig.count("get-anomalies"), 1);
    assert_eq!(rig.store.cost_asked_at(THREE).unwrap(), None);
}

#[tokio::test]
async fn costs_switched_off_between_two_profiles_ask_no_more() {
    costs_changed_between_two_profiles(async |rig| rig.save(|s| s.aws.costs = false).await).await;
}

#[tokio::test]
async fn a_profile_no_longer_chosen_for_costs_is_not_asked() {
    costs_changed_between_two_profiles(async |rig| {
        rig.save(|s| s.aws.cost_profiles = vec!["prod".into()])
            .await
    })
    .await;
}

#[tokio::test]
async fn a_profile_gone_from_the_file_is_not_asked_about_costs() {
    costs_changed_between_two_profiles(async |rig| rig.write(&[prod()])).await;
}

/// An alarm round with every place taken, then changed: no further command.
async fn alarms_changed_in_a_round(change: impl AsyncFnOnce(&mut Rig)) {
    let mut rig = rig(&[prod(), staging(), lab()], &[WEST, CENTRAL]).await;
    rig.hold(&[]);
    let engine = rig.engine();
    let round = tokio::spawn(async move { engine.aws_alarm_round().await });
    rig.held(3).await;
    change(&mut rig).await;
    rig.release();
    round.await.unwrap();
    assert_eq!(rig.count("describe-alarms"), 3);
}

#[tokio::test]
async fn disconnecting_ends_the_round() {
    alarms_changed_in_a_round(async |rig| {
        rig.ok("connectors.disconnect", json!({"name": "aws"}))
            .await;
    })
    .await;
}

#[tokio::test]
async fn switching_alarms_off_ends_the_round() {
    alarms_changed_in_a_round(async |rig| rig.set(|s| s.aws.alarms = false)).await;
}

#[tokio::test]
async fn clearing_the_tag_ends_the_round() {
    alarms_changed_in_a_round(async |rig| rig.set(|s| s.aws.tag_key = String::new())).await;
}

#[tokio::test]
async fn silence_and_throttling_end_the_questions_to_a_profile_and_region() {
    for answer in [Answer::Silent, Answer::Slow] {
        let mut rig = rig(&[prod()], &[WEST]).await;
        rig.fire(ONE, WEST, "gone", 600);
        rig.alarms().await;
        rig.quiet(ONE, WEST, "gone");
        for n in 0..10 {
            rig.fire(ONE, WEST, &format!("new-{n}"), 600);
        }
        rig.wrong("cloudwatch list-tags-for-resource", "*", "*", answer);
        rig.ran();
        rig.alarms().await;
        let tags = rig.count("list-tags-for-resource");
        assert!((1..=3).contains(&tags), "{tags} tag questions");
        assert_eq!(rig.listed().await, [id_of(ONE, WEST, "gone")]);
    }
}

#[tokio::test]
async fn throttling_does_not_hide_the_same_alarms_for_ever() {
    let mut rig = rig(&[prod()], &[WEST]).await;
    for n in 0..10 {
        rig.fire(ONE, WEST, &format!("a-{n}"), 600);
    }
    for _ in 0..8 {
        rig.world().tags_left = Some(2);
        rig.alarms().await;
    }
    assert_eq!(rig.listed().await.len(), 10);
}

#[tokio::test]
async fn the_cost_check_does_not_wait_for_a_long_alarm_round() {
    let mut rig = rig(&[prod()], &[WEST]).await;
    for n in 0..8 {
        rig.fire(ONE, WEST, &format!("a-{n}"), 600);
    }
    rig.hold(&["list-tags-for-resource"]);
    // Wakes the loop, which would not look by itself for an hour.
    rig.save(|s| s.aws.cost_min_usd = 1.0).await;
    let asked = || rig.count("get-anomalies") == 1;
    until("the cost question", asked).await;
    rig.release();
}

#[tokio::test]
async fn refresh_answers_after_twenty_seconds_while_the_round_goes_on() {
    let mut rig = rig(&[prod()], &[WEST]).await;
    rig.fire(ONE, WEST, "a", 600);
    rig.hold(&["describe-alarms"]);
    rig.client.send(7, "inbox.refresh", json!({})).await;
    rig.held(1).await;
    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(21)).await;
    tokio::time::resume();
    let answer = tokio::time::timeout(Duration::from_secs(5), rig.client.recv()).await;
    assert!(answer.is_ok(), "Refresh still waits");
    let mut watcher = rig.watch().await;
    rig.release();
    let item = id_of(ONE, WEST, "a");
    until("the item", || {
        rig.store.get_source_item(&item).unwrap().is_some()
    })
    .await;
    let events = rig.events(&mut watcher).await;
    assert!(changed(&events), "{events:?}");
}

#[tokio::test]
async fn expired_logins_and_silence_otherwise_count_as_unreachable() {
    let mut rig = rig(&[prod(), lab()], &[WEST]).await;
    rig.wrong("*", "lab", "*", Answer::Expired);
    rig.wrong("*", "prod", "*", Answer::Silent);
    for _ in 0..3 {
        rig.alarms().await;
    }
    let entry = rig.entry().await;
    assert_eq!(entry["state"], "unreachable", "{entry}");
}

// ---- What the apps are told ----

fn changed(events: &[Value]) -> bool {
    events.iter().any(|e| e["type"] == "inbox_changed")
}

#[tokio::test]
async fn a_cost_that_goes_is_told() {
    let mut rig = rig(&[prod()], &[WEST]).await;
    rig.anomaly(ONE, "a", 10.0, 1);
    rig.costs().await;
    rig.world().anomalies.clear();
    rig.later(8 * DAY);
    let mut watcher = rig.watch().await;
    rig.costs().await;
    assert!(changed(&rig.events(&mut watcher).await));
}

#[tokio::test]
async fn a_changed_file_that_hides_items_is_told() {
    let mut rig = rig(&[prod(), staging()], &[WEST]).await;
    rig.fire(TWO, WEST, "a", 600);
    rig.alarms().await;
    let mut watcher = rig.watch().await;
    rig.write(&[prod()]);
    rig.alarms().await;
    assert!(changed(&rig.events(&mut watcher).await));
}

#[tokio::test]
async fn a_cost_item_whose_anomaly_is_not_stored_goes() {
    let mut rig = rig(&[prod()], &[WEST]).await;
    rig.anomaly(ONE, "a", 10.0, 1);
    rig.costs().await;
    rig.database("DELETE FROM anomalies;");
    rig.costs().await;
    assert_eq!(rig.listed().await, [""; 0]);
}

#[tokio::test]
async fn the_costs_of_a_profile_show_as_soon_as_they_are_read() {
    let mut rig = rig(&[prod(), staging()], &[WEST]).await;
    rig.anomaly(ONE, "a", 10.0, 1);
    rig.hold(&["get-anomalies", "staging"]);
    let engine = rig.engine();
    let round = tokio::spawn(async move { engine.aws_cost_round().await });
    rig.held(1).await;
    assert_eq!(rig.listed().await, [cost_id(ONE, "a")]);
    rig.release();
    round.await.unwrap();
}

#[tokio::test]
async fn new_alarms_show_as_soon_as_their_profile_and_region_are_read() {
    let mut rig = rig(&[prod()], &[WEST, CENTRAL]).await;
    rig.fire(ONE, WEST, "a", 600);
    let mut watcher = rig.watch().await;
    rig.hold(&["describe-alarms", CENTRAL]);
    let engine = rig.engine();
    let round = tokio::spawn(async move { engine.aws_alarm_round().await });
    let item = id_of(ONE, WEST, "a");
    until("the item", || {
        rig.store.get_source_item(&item).unwrap().is_some()
    })
    .await;
    assert!(changed(&rig.events(&mut watcher).await));
    rig.release();
    round.await.unwrap();
}

#[tokio::test]
async fn an_amount_that_was_not_shown_is_not_noted_as_seen() {
    let mut rig = rig(&[prod()], &[WEST]).await;
    rig.anomaly(ONE, "a", 10.0, 1);
    rig.costs().await;
    rig.save(|s| s.aws.cost_min_usd = 100.0).await;
    rig.ok("inbox.dismiss_many", json!({"ids": [cost_id(ONE, "a")]}))
        .await;
    assert_eq!(rig.store.anomalies().unwrap()[0].impact_seen_usd, None);
}

#[tokio::test]
async fn a_cost_seen_at_nothing_is_new_again_from_one_dollar() {
    let mut rig = rig(&[prod()], &[WEST]).await;
    rig.set(|s| s.aws.cost_min_usd = 0.0);
    rig.anomaly(ONE, "a", 0.0, 1);
    rig.costs().await;
    let id = cost_id(ONE, "a");
    rig.ok("inbox.open", json!({"id": id})).await;
    for (impact, seen) in [(0.99, true), (1.0, false)] {
        rig.later(DAY);
        rig.anomaly(ONE, "a", impact, 1);
        rig.costs().await;
        assert_eq!(rig.item(&id).seen, seen, "{impact}");
    }
}

const NO_COST_ANSWER: &str =
    "AWS did not answer the cost question. Switchyard asks again tomorrow.";

// ---- What changes while the tags are read ----

async fn changed_while_tags_are_read(change: impl AsyncFnOnce(&mut Rig)) {
    let mut rig = rig(&[prod()], &[WEST]).await;
    for n in 0..10 {
        rig.fire(ONE, WEST, &format!("a-{n}"), 600);
    }
    rig.hold(&["list-tags-for-resource"]);
    let engine = rig.engine();
    let round = tokio::spawn(async move { engine.aws_alarm_round().await });
    rig.held(3).await;
    change(&mut rig).await;
    rig.release();
    round.await.unwrap();
    assert_eq!(
        rig.count("list-tags-for-resource"),
        3,
        "no further question"
    );
    assert_eq!(rig.store.list_source_items().unwrap(), []);
}

#[tokio::test]
async fn a_changed_tag_value_ends_the_round() {
    changed_while_tags_are_read(async |rig| rig.set(|s| s.aws.tag_value = "other".into())).await;
}

#[tokio::test]
async fn a_region_taken_out_ends_the_round() {
    changed_while_tags_are_read(async |rig| rig.set(|s| s.aws.regions = vec![CENTRAL.into()]))
        .await;
}

#[tokio::test]
async fn a_profile_switched_off_ends_the_round() {
    changed_while_tags_are_read(async |rig| {
        let off = json!({"name": "prod", "on": false});
        rig.set(|s| s.aws.profiles = vec![serde_json::from_value(off).unwrap()]);
    })
    .await;
}

// ---- Problems of a profile ----

#[tokio::test]
async fn an_alarm_round_keeps_what_is_wrong_with_the_costs() {
    let mut rig = rig(&[prod()], &[WEST]).await;
    rig.wrong("ce get-anomalies", "*", "*", Answer::Refused);
    rig.costs().await;
    let missing = "The permission ce:GetAnomalies is missing.";
    assert_eq!(rig.said_of("prod").await["problem"], missing);
    // Core knows of it only from what it stored, as the next question is a day away.
    rig.restart().await;
    rig.alarms().await;
    assert_eq!(rig.said_of("prod").await["problem"], missing);
}

// ---- A loop with nothing to do ----

#[tokio::test]
async fn nothing_is_read_or_asked_until_aws_is_connected() {
    let mut rig = rig_with(&[prod()], &[WEST], Duration::from_millis(30)).await;
    until("rounds", || rig.count("describe-alarms") >= 1).await;
    rig.ok("connectors.disconnect", json!({"name": "aws"}))
        .await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    rig.ran();
    // A loop that still looked at the settings would take this for a connection.
    rig.set(|s| s.enabled_sources.push(SourceKind::Aws));
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(rig.ran(), [""; 0]);
}

#[tokio::test]
async fn a_cost_that_aws_still_gives_stays_however_old() {
    let mut rig = rig(&[prod()], &[WEST]).await;
    rig.anomaly(ONE, "a", 10.0, 30);
    rig.costs().await;
    assert_eq!(rig.listed().await, [cost_id(ONE, "a")]);
}
