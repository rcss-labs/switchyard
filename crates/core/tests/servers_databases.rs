//! What is saved of a database among an agent's servers. Who gets its password is in
//! `servers_database_secret.rs`. The key store is a stand-in in memory.

mod common;

use common::direct::{error, id_of, rig_on, RemoteHost, Rig, Services, Yard};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use switchyard_core::config::CoreConfig;
use switchyard_intake::{FakeHttp, HttpResponse};
use switchyard_proto::error_code;
use switchyard_secrets::{
    Broker, CommandOutput, CommandRunner, CommandSpec, KeychainBackend, KeychainError, Platform,
    Secret,
};

const PASSWORD: &str = "database-password-77e1";
const CERT: &str = "MIIBshowncertificate";
/// `AQID` and `BAUG`, as a CA file holds them.
const CA: &str = "-----BEGIN CERTIFICATE-----\nAQID\n-----END CERTIFICATE-----\n";
const OTHER_CA: &str = "-----BEGIN CERTIFICATE-----\nBAUG\n-----END CERTIFICATE-----\n";
const INVALID: i64 = error_code::INVALID_PARAMS;
const CONFLICT: i64 = error_code::CONFLICT;

#[derive(Default)]
struct Keychain {
    entries: Mutex<HashMap<(String, String), Secret>>,
    /// Milliseconds the next writes take.
    slow_set: AtomicU64,
}

impl KeychainBackend for Keychain {
    fn get(&self, service: &str, account: &str) -> Result<Option<Secret>, KeychainError> {
        let key = (service.to_string(), account.to_string());
        Ok(self.entries.lock().unwrap().get(&key).cloned())
    }
    fn exists(&self, service: &str, account: &str) -> Result<bool, KeychainError> {
        self.get(service, account).map(|v| v.is_some())
    }
    fn set(&self, service: &str, account: &str, value: &Secret) -> Result<(), KeychainError> {
        std::thread::sleep(Duration::from_millis(self.slow_set.load(Ordering::SeqCst)));
        let key = (service.to_string(), account.to_string());
        self.entries.lock().unwrap().insert(key, value.clone());
        Ok(())
    }
    fn delete(&self, service: &str, account: &str) -> Result<(), KeychainError> {
        let key = (service.to_string(), account.to_string());
        self.entries.lock().unwrap().remove(&key);
        Ok(())
    }
}

struct NoCommands;
impl CommandRunner for NoCommands {
    fn run(&self, _: &CommandSpec) -> std::io::Result<CommandOutput> {
        Err(std::io::Error::other("no commands here"))
    }
}

struct World {
    rig: Rig,
    keychain: Arc<Keychain>,
    yards: Vec<Yard>,
}

async fn world_with(tweak: impl FnOnce(&mut CoreConfig)) -> World {
    let keychain = Arc::new(Keychain::default());
    let broker = Broker::new(Arc::new(NoCommands))
        .with_platform(Platform::MacOs)
        .with_keychain(keychain.clone());
    let http = FakeHttp::new(|_| HttpResponse::json(200, &json!({})));
    let services: Services = (Arc::new(broker), Arc::new(http));
    World {
        rig: rig_on(tweak, Some(services)).await,
        keychain,
        yards: Vec::new(),
    }
}

async fn world() -> World {
    world_with(|_| {}).await
}

fn attempt() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    format!("{:032x}", NEXT.fetch_add(1, Ordering::SeqCst))
}

/// `value` with the fields of `extra`; `null` takes a field out.
fn with(mut value: Value, extra: Value) -> Value {
    let all = value.as_object_mut().unwrap();
    all.extend(extra.as_object().unwrap().clone());
    all.retain(|_, v| !v.is_null());
    value
}

fn ssh(name: &str) -> Value {
    json!({"name": name, "protocol": "ssh", "address": "jump.internal", "user": "deploy",
        "auth": "password"})
}

fn postgres(name: &str) -> Value {
    json!({"name": name, "protocol": "postgres", "address": "db.internal", "user": "agent_ro",
        "auth": "password", "tls": {"mode": "public"}})
}

fn under_ca(name: &str, ca: &str) -> Value {
    with(
        postgres(name),
        json!({"tls": {"mode": "ca", "ca": ca}, "ca_name": "rds.pem"}),
    )
}

fn sso() -> Value {
    json!({"profile": "admin", "region": "eu-west-1"})
}

fn named<'a>(list: &'a Value, name: &str) -> &'a Value {
    let servers = list["servers"].as_array().unwrap();
    servers.iter().find(|s| s["name"] == name).unwrap()
}

impl World {
    async fn agent(&mut self) -> String {
        let id = id_of(&self.rig.scratch(json!({})).await);
        self.yards.push(self.rig.yard(&id).await);
        self.rig
            .wait_for(&id, "running", |s| {
                s["state"] == "running" || s["state"] == "waiting_on_me"
            })
            .await;
        id
    }

    async fn list(&mut self, session: &str) -> Value {
        self.rig
            .ok("servers.list", json!({"session_id": session}))
            .await
    }

    async fn server(&mut self, session: &str, id: &str) -> Value {
        let list = self.list(session).await;
        let servers = list["servers"].as_array().unwrap();
        servers.iter().find(|s| s["id"] == id).unwrap().clone()
    }

    async fn add(&mut self, session: &str, server: Value, secret: Option<&str>) -> String {
        let name = server["name"].as_str().unwrap().to_string();
        let mut params = json!({"session_id": session, "server": server});
        if let Some(secret) = secret {
            params["secret"] = json!(secret);
        }
        let list = self.rig.ok("servers.save", params).await;
        named(&list, &name)["id"].as_str().unwrap().to_string()
    }

    /// Saves `server` over the one with this id.
    async fn change(&mut self, session: &str, id: &str, server: Value) -> Value {
        let server = with(server, json!({"id": id}));
        let params = json!({"session_id": session, "server": server});
        self.rig.ok("servers.save", params).await;
        self.server(session, id).await
    }

    /// The code, the sentence and the field of a refused save.
    async fn refused(&mut self, session: &str, params: Value) -> (i64, String, Value) {
        let params = with(params, json!({"session_id": session}));
        let answer = self.rig.client.call(1, "servers.save", params).await;
        let (code, message) = error(&answer);
        (code, message, answer["error"]["data"]["field"].clone())
    }

    async fn host_key(&mut self, session: &str, id: &str, attempt: &str, extra: Value) -> Value {
        let revision = self.server(session, id).await["revision"].clone();
        let params = json!({"session_id": session, "id": id, "revision": revision,
            "attempt": attempt, "asked": "db.internal:5432"});
        let answer = self
            .rig
            .client
            .call(1, "servers.host_key", with(params, extra))
            .await;
        assert!(answer.get("error").is_none(), "{answer}");
        answer["result"]["lines"].clone()
    }

    /// A query as `yard` makes it under a public authority or a CA file: the certificate, the
    /// password when there is one, and an `ok` with what the check found.
    async fn checked(&mut self, session: &str, id: &str) {
        self.check(session, id, true).await;
        let server = self.server(session, id).await;
        assert_eq!(server["access"]["reads_only"], true, "{server}");
    }

    async fn check(&mut self, session: &str, id: &str, reads_only: bool) {
        let attempt = attempt();
        let trust = json!({"key_type": "x509", "key": CERT, "trust": "authority"});
        self.host_key(session, id, &attempt, trust).await;
        let server = self.server(session, id).await;
        let of = json!({"session_id": session, "id": id, "revision": server["revision"],
            "attempt": attempt});
        if server["auth"] == "password" {
            let ask = with(of.clone(), json!({"prompt": server["protocol"]}));
            assert_eq!(self.rig.ok("servers.secret", ask).await["secret"], PASSWORD);
        }
        let ok = json!({"outcome": "ok",
            "access": {"reads_only": reads_only, "findings": []}});
        self.rig.ok("servers.result", with(of, ok)).await;
    }

    /// The row as it is stored.
    fn stored(&self, session: &str, id: &str) -> Value {
        let rows = self.rig.store().servers_of(session).unwrap();
        let row = rows.into_iter().find(|row| row.id == id).unwrap();
        serde_json::from_str(&row.data).unwrap()
    }
}

/// From the first save to a changed certificate rule, with the rules of who gets the password.
#[tokio::test]
async fn the_whole_life_of_a_saved_database() {
    let mut w = world().await;
    let s = w.agent().await;
    let id = w.add(&s, under_ca("orders", CA), Some(PASSWORD)).await;
    let first = attempt();
    let lines = w.host_key(&s, &id, &first, json!({})).await;
    assert_eq!(lines, json!(["db.internal:5432 x509-ca AQID"]));
    w.checked(&s, &id).await;
    let before = w.server(&s, &id).await;
    assert_eq!(before["state"], "ready", "{before}");
    assert_eq!(before["host_key"]["state"], "accepted");

    // An attempt that has shown its certificate when the owner changes the rule.
    let late = attempt();
    let trust = json!({"key_type": "x509", "key": CERT, "trust": "authority"});
    w.host_key(&s, &id, &late, trust).await;
    let after = w.change(&s, &id, postgres("orders")).await;
    assert_eq!(
        after["revision"].as_u64(),
        before["revision"].as_u64().map(|r| r + 1)
    );
    assert!(after.get("access").is_none(), "{after}");
    assert_eq!(after["host_key"], json!({"state": "none"}));
    assert_eq!(after["state"], "new");
    assert_eq!(w.stored(&s, &id).get("ca"), None);
    for (revision, sentence) in [
        (
            &before["revision"],
            "The server has changed since this connection was made.",
        ),
        // The same attempt under the new rule has shown nothing.
        (
            &after["revision"],
            "The server's certificate is not accepted.",
        ),
    ] {
        let params = json!({"session_id": s, "id": id, "revision": revision,
            "attempt": late, "prompt": "postgres"});
        let answer = w.rig.client.call(1, "servers.secret", params).await;
        let refusal = (error_code::CREDENTIALS_UNAVAILABLE, sentence.to_string());
        assert_eq!(error(&answer), refusal, "{answer}");
    }
}

#[tokio::test]
async fn a_database_is_saved_and_listed_with_its_fields() {
    let mut w = world().await;
    let s = w.agent().await;
    let jump = w.add(&s, ssh("jump"), Some(PASSWORD)).await;
    let full = with(
        under_ca("orders", CA),
        json!({"database": "shop", "port": 6432, "through": jump,
            "limits": {"seconds": 60, "rows": 10}, "hide": ["email", "*name*"]}),
    );
    let id = w.add(&s, full, Some(PASSWORD)).await;
    let events = with(
        postgres("events"),
        json!({"protocol": "mongodb", "database": "events", "tls": {"mode": "pinned"}}),
    );
    w.add(&s, events, Some(PASSWORD)).await;

    let list = w.list(&s).await;
    let orders = named(&list, "orders");
    assert_eq!(orders["protocol"], "postgres");
    assert_eq!(orders["database"], "shop");
    assert_eq!(orders["through"], json!(jump));
    assert_eq!(orders["limits"], json!({"seconds": 60, "rows": 10}));
    assert_eq!(orders["hide"], json!(["email", "*name*"]));
    assert_eq!(orders["has_secret"], true);
    assert_eq!(
        orders["tls"],
        json!({"mode": "ca", "ca": {"name": "rds.pem", "certificates": 1,
            "sha256": "039058c6f2c0cb492c533b0a4d14ef77cc0f78abccced5287d84a1a2011cfb81"}})
    );
    // Saved without limits: the defaults.
    assert_eq!(
        named(&list, "events")["limits"],
        json!({"seconds": 30, "rows": 500})
    );
    assert_eq!(list["protocols"], json!(["ssh", "rdp"]));
    assert_eq!(list["database_protocols"], json!(["postgres", "mongodb"]));
    let howto = |of: &str| list["database_howto"][of].as_str().unwrap().to_string();
    assert!(howto("postgres").contains("REVOKE CREATE ON SCHEMA public FROM PUBLIC"));
    assert!(howto("mongodb").contains("role: \"read\", db: \"DATABASE\""));
    // `yard` logs in against `admin`, wherever the data is.
    assert!(howto("mongodb").contains("getSiblingDB(\"admin\").createUser"));
    // Neither the text of the CA file nor its certificates are in any answer.
    let answer = list.to_string();
    assert!(!answer.contains("AQID"), "{answer}");
    assert!(!answer.contains("BEGIN CERTIFICATE"), "{answer}");
    assert_eq!(w.stored(&s, &id)["ca"], json!(["AQID"]));

    // A private key in the file is refused, and nothing of the file is stored.
    let key = format!("{CA}-----BEGIN PRIVATE KEY-----\nBwgJ\n-----END PRIVATE KEY-----\n");
    let params = json!({"server": under_ca("keyed", &key), "secret": PASSWORD});
    let (code, message, field) = w.refused(&s, params).await;
    assert_eq!((code, field), (INVALID, json!("tls")), "{message}");
    assert_eq!(w.list(&s).await, list);
}

#[tokio::test]
async fn the_ca_stays_when_a_change_sends_none() {
    let mut w = world().await;
    let s = w.agent().await;
    let id = w.add(&s, under_ca("orders", CA), Some(PASSWORD)).await;
    w.checked(&s, &id).await;
    let before = w.server(&s, &id).await;
    let kept = with(postgres("orders"), json!({"tls": {"mode": "ca"}}));
    assert_eq!(w.change(&s, &id, kept.clone()).await, before);
    // The same file again is no change either.
    assert_eq!(w.change(&s, &id, under_ca("orders", CA)).await, before);
    assert_eq!(w.stored(&s, &id)["ca"], json!(["AQID"]));

    // Without a stored one a text is needed.
    let other = w.add(&s, postgres("other"), Some(PASSWORD)).await;
    for params in [
        json!({"server": with(kept.clone(), json!({"id": other, "name": "other"}))}),
        json!({"server": with(kept, json!({"name": "third"}))}),
    ] {
        let (code, message, field) = w.refused(&s, params).await;
        assert_eq!((code, field), (INVALID, json!("tls")), "{message}");
    }
}

#[tokio::test]
async fn another_ca_forgets_the_accepted_certificate_and_grows_the_revision() {
    let mut w = world().await;
    let s = w.agent().await;
    let id = w.add(&s, under_ca("orders", CA), Some(PASSWORD)).await;
    w.checked(&s, &id).await;
    let before = w.server(&s, &id).await;
    let after = w.change(&s, &id, under_ca("orders", OTHER_CA)).await;
    assert_eq!(
        after["revision"].as_u64(),
        before["revision"].as_u64().map(|r| r + 1)
    );
    assert_eq!(after["host_key"], json!({"state": "none"}));
    assert!(after.get("access").is_none() && after.get("worked_at").is_none());
    let stored = w.stored(&s, &id);
    assert_eq!(stored["ca"], json!(["BAUG"]));
    assert_eq!(stored.get("accepted"), None, "{stored}");
}

#[tokio::test]
async fn what_changes_the_login_grows_the_revision_and_forgets_access() {
    let mut w = world().await;
    let s = w.agent().await;
    let jump = w.add(&s, ssh("jump"), Some(PASSWORD)).await;
    let id = w.add(&s, postgres("orders"), Some(PASSWORD)).await;
    let base = postgres("orders");
    let aws = with(base.clone(), json!({"auth": "aws_sso", "aws": sso()}));
    let eu = json!({"profile": "admin", "region": "us-east-1"});
    // Each row is saved over the one before it.
    let grows = [
        with(base.clone(), json!({"database": "shop"})),
        with(base.clone(), json!({"tls": {"mode": "pinned"}})),
        base.clone(),
        with(base.clone(), json!({"through": jump})),
        with(base.clone(), json!({"user": "other_ro"})),
        with(base.clone(), json!({"address": "replica.internal"})),
        with(base.clone(), json!({"port": 6432})),
        aws.clone(),
        with(aws.clone(), json!({"aws": eu})),
        base.clone(),
    ];
    for server in grows {
        // A check under a public authority, whatever the next change is.
        w.change(&s, &id, base.clone()).await;
        let from = if server.get("aws").is_some() && server["aws"] != sso() {
            aws.clone()
        } else {
            base.clone()
        };
        let from = if server == base {
            with(base.clone(), json!({"database": "shop"}))
        } else {
            from
        };
        w.change(&s, &id, from.clone()).await;
        if from["auth"] == "password" {
            let params = json!({"session_id": s, "secret": PASSWORD,
                "server": with(from, json!({"id": id}))});
            w.rig.ok("servers.save", params).await;
        }
        w.checked(&s, &id).await;
        let before = w.server(&s, &id).await["revision"].as_u64().unwrap();
        let after = w.change(&s, &id, server.clone()).await;
        assert_eq!(after["revision"].as_u64(), Some(before + 1), "{server}");
        assert!(after.get("access").is_none(), "{server}: {after}");
    }

    w.change(&s, &id, base.clone()).await;
    let params = json!({"session_id": s, "secret": PASSWORD,
        "server": with(base.clone(), json!({"id": id}))});
    w.rig.ok("servers.save", params.clone()).await;
    w.checked(&s, &id).await;
    let before = w.server(&s, &id).await;
    for extra in [
        json!({"limits": {"seconds": 5, "rows": 5}}),
        json!({"hide": ["email"]}),
        json!({"name": "renamed"}),
    ] {
        let after = w.change(&s, &id, with(base.clone(), extra.clone())).await;
        assert_eq!(after["revision"], before["revision"], "{extra}");
        assert_eq!(after["access"], before["access"], "{extra}");
    }
    // A new password is a new login.
    w.rig.ok("servers.save", params).await;
    let after = w.server(&s, &id).await;
    assert_eq!(
        after["revision"].as_u64(),
        before["revision"].as_u64().map(|r| r + 1)
    );
    assert!(after.get("access").is_none(), "{after}");
}

#[tokio::test]
async fn a_certificate_believed_under_an_authority_is_not_one_the_owner_pinned() {
    let mut w = world().await;
    let s = w.agent().await;
    let id = w.add(&s, postgres("orders"), Some(PASSWORD)).await;
    w.checked(&s, &id).await;
    assert_eq!(w.stored(&s, &id)["accepted"]["key"], CERT);
    let pinned = with(postgres("orders"), json!({"tls": {"mode": "pinned"}}));
    let server = w.change(&s, &id, pinned).await;
    assert_eq!(server["host_key"], json!({"state": "none"}));
    assert_eq!(w.stored(&s, &id).get("accepted"), None);
}

#[tokio::test]
async fn a_change_of_the_login_ends_the_hold_of_one_that_could_write() {
    let mut w = world().await;
    let s = w.agent().await;
    let id = w.add(&s, postgres("orders"), Some(PASSWORD)).await;
    w.check(&s, &id, false).await;
    assert_eq!(w.stored(&s, &id)["refused"]["kind"], "can_write");
    let other = with(postgres("orders"), json!({"user": "other_ro"}));
    let server = w.change(&s, &id, other).await;
    assert!(server.get("access").is_none(), "{server}");
    assert!(server.get("problem").is_none(), "{server}");
    assert_eq!(w.stored(&s, &id).get("refused"), None);
    // The password goes out again.
    w.checked(&s, &id).await;
}

/// A password is for the server or database it was typed for.
#[tokio::test]
async fn a_password_does_not_move_between_a_server_and_a_database() {
    let mut w = world().await;
    let s = w.agent().await;
    let id = w.add(&s, ssh("orders"), Some(PASSWORD)).await;
    let mongo = with(
        postgres("orders"),
        json!({"protocol": "mongodb", "database": "events"}),
    );
    for server in [postgres("orders"), mongo, ssh("orders")] {
        let params = json!({"session_id": s, "secret": PASSWORD,
            "server": with(ssh("orders"), json!({"id": id}))});
        // From what it was: a password is saved again for it.
        let before = w.server(&s, &id).await;
        if before["has_secret"] == false {
            let now = match before["protocol"].as_str().unwrap() {
                "ssh" => ssh("orders"),
                "mongodb" => with(
                    postgres("orders"),
                    json!({"protocol": "mongodb", "database": "events"}),
                ),
                _ => postgres("orders"),
            };
            let again = with(params, json!({"server": with(now, json!({"id": id}))}));
            w.rig.ok("servers.save", again).await;
        }
        let before = w.server(&s, &id).await;
        assert_eq!(before["has_secret"], true);
        if before["protocol"] == server["protocol"] {
            continue;
        }
        let after = w.change(&s, &id, server.clone()).await;
        assert_eq!(after["protocol"], server["protocol"]);
        assert_eq!(
            after["revision"].as_u64(),
            before["revision"].as_u64().map(|r| r + 1)
        );
        assert_eq!(after["has_secret"], false, "{server}");
        assert!(w.keychain.entries.lock().unwrap().is_empty(), "{server}");
    }
    // One that comes with the change is the new one.
    let params = json!({"session_id": s, "secret": PASSWORD,
        "server": with(postgres("orders"), json!({"id": id}))});
    w.rig.ok("servers.save", params).await;
    assert_eq!(w.server(&s, &id).await["has_secret"], true);
    w.checked(&s, &id).await;
}

#[tokio::test]
async fn a_cleared_field_stays_cleared() {
    let mut w = world().await;
    let s = w.agent().await;
    let jump = w.add(&s, ssh("jump"), Some(PASSWORD)).await;
    let full = with(
        postgres("orders"),
        json!({"database": "shop", "through": jump, "hide": ["email"],
            "auth": "aws_sso", "aws": sso()}),
    );
    let id = w.add(&s, full, None).await;
    w.change(&s, &id, postgres("orders")).await;
    let server = w.server(&s, &id).await;
    let stored = w.stored(&s, &id);
    for field in ["database", "through", "hide", "aws", "access"] {
        assert!(server.get(field).is_none(), "{field}: {server}");
        assert!(stored["server"].get(field).is_none(), "{field}: {stored}");
    }
}

#[tokio::test]
async fn a_field_of_a_newer_version_is_still_kept() {
    let mut w = world().await;
    let s = w.agent().await;
    let id = w.add(&s, under_ca("orders", CA), Some(PASSWORD)).await;
    let store = w.rig.store();
    let row = store.servers_of(&s).unwrap().remove(0);
    let mut data: Value = serde_json::from_str(&row.data).unwrap();
    data["later"] = json!(1);
    data["server"]["colour"] = json!("red");
    let data = data.to_string();
    store
        .put_server(&switchyard_store::StoredServer { data, ..row })
        .unwrap();
    w.change(&s, &id, postgres("orders")).await;
    let stored = w.stored(&s, &id);
    assert_eq!(stored["later"], 1);
    assert_eq!(stored["server"]["colour"], "red");
}

#[tokio::test]
async fn through_names_an_ssh_server_of_the_same_agent() {
    let mut w = world().await;
    let s = w.agent().await;
    let other = w.agent().await;
    let rdp = with(ssh("desk"), json!({"protocol": "rdp"}));
    let rdp = w.add(&s, rdp, Some(PASSWORD)).await;
    let database = w.add(&s, postgres("first"), Some(PASSWORD)).await;
    let theirs = w.add(&other, ssh("jump"), Some(PASSWORD)).await;
    // An SSH server that is to become a database cannot go through itself.
    let own = w.add(&s, ssh("own"), Some(PASSWORD)).await;
    let through = |id: &str| json!({"server": with(postgres("orders"), json!({"through": id}))});
    let itself = json!({"server": with(postgres("own"), json!({"id": own, "through": own}))});
    let cases = [
        through(&rdp),
        through(&database),
        through(&theirs),
        through("0000"),
        itself,
    ];
    for params in cases {
        let (code, message, field) = w.refused(&s, params.clone()).await;
        assert_eq!((code, field), (INVALID, json!("through")), "{params}");
        assert_eq!(message, "Choose an SSH server of this agent.");
    }
    assert_eq!(w.keychain.entries.lock().unwrap().len(), 4);
}

#[tokio::test]
async fn a_server_on_the_way_is_not_removed_or_turned_into_rdp() {
    let mut w = world().await;
    let s = w.agent().await;
    let jump = w.add(&s, ssh("jump"), Some(PASSWORD)).await;
    let behind = with(postgres("orders"), json!({"through": jump}));
    let id = w.add(&s, behind, Some(PASSWORD)).await;
    let sentence = "orders goes through this server. Change or remove orders first.";
    let params = json!({"session_id": s, "id": jump});
    assert_eq!(
        w.rig.err("servers.remove", params.clone()).await,
        (CONFLICT, sentence.to_string())
    );
    for protocol in ["rdp", "postgres"] {
        let changed = with(
            postgres("jump"),
            json!({"id": jump, "protocol": protocol,
                "tls": if protocol == "rdp" { Value::Null } else { json!({"mode": "public"}) }}),
        );
        let (code, message, _) = w.refused(&s, json!({"server": changed})).await;
        assert_eq!((code, message.as_str()), (CONFLICT, sentence), "{protocol}");
    }
    assert_eq!(w.server(&s, &jump).await["protocol"], "ssh");
    w.change(&s, &id, postgres("orders")).await;
    w.rig.ok("servers.remove", params).await;
}

/// Behind another SSH server the same address may be another database.
#[tokio::test]
async fn a_changed_server_on_the_way_forgets_what_was_checked_behind_it() {
    let mut w = world().await;
    let s = w.agent().await;
    let jump = w.add(&s, ssh("jump"), Some(PASSWORD)).await;
    let behind = with(postgres("orders"), json!({"through": jump}));
    let id = w.add(&s, behind, Some(PASSWORD)).await;
    let direct = w.add(&s, postgres("direct"), Some(PASSWORD)).await;
    w.checked(&s, &id).await;
    w.checked(&s, &direct).await;
    let before = w.server(&s, &id).await;
    let beside = w.server(&s, &direct).await;

    w.change(&s, &jump, ssh("renamed")).await;
    assert_eq!(w.server(&s, &id).await["access"], before["access"]);

    let moved = with(ssh("renamed"), json!({"address": "other.internal"}));
    w.change(&s, &jump, moved.clone()).await;
    let after = w.server(&s, &id).await;
    assert!(after.get("access").is_none(), "{after}");
    assert_eq!(after["state"], "new");
    // A check that began on the old way can no longer be told.
    let revision = before["revision"].as_u64().unwrap();
    assert_eq!(after["revision"].as_u64(), Some(revision + 1));
    assert_eq!(w.server(&s, &direct).await, beside);

    // A login that could write stays held until the owner tries or changes it.
    w.check(&s, &id, false).await;
    let again = with(moved, json!({"port": 2222}));
    w.change(&s, &jump, again).await;
    assert_eq!(w.stored(&s, &id)["refused"]["kind"], "can_write");
    assert_eq!(w.server(&s, &id).await["state"], "needs_you");
}

/// The key store is waited for between the check and the write of the row.
#[tokio::test(flavor = "multi_thread")]
async fn a_server_that_goes_while_a_database_is_saved_is_not_gone_through() {
    let mut w = world().await;
    let s = w.agent().await;
    let jump = w.add(&s, ssh("jump"), None).await;
    w.keychain.slow_set.store(600, Ordering::SeqCst);
    let behind = with(postgres("orders"), json!({"through": jump}));
    let params = json!({"session_id": s, "server": behind, "secret": PASSWORD});
    let mut app = common::Client::connect(&w.rig.cfg.socket_path).await;
    let saving = tokio::spawn(async move { app.call(1, "servers.save", params).await });
    tokio::time::sleep(Duration::from_millis(200)).await;
    w.rig
        .ok("servers.remove", json!({"session_id": s, "id": jump}))
        .await;
    let answer = saving.await.unwrap();
    assert_eq!(error(&answer).0, INVALID, "{answer}");
    assert_eq!(w.list(&s).await["servers"], json!([]));
    assert_eq!(w.keychain.entries.lock().unwrap().len(), 0);
}

#[tokio::test]
async fn an_aws_login_keeps_no_secret() {
    let mut w = world().await;
    let s = w.agent().await;
    let aws = with(postgres("orders"), json!({"auth": "aws_sso", "aws": sso()}));
    let params = json!({"server": aws, "secret": PASSWORD});
    let (code, message, field) = w.refused(&s, params).await;
    assert_eq!((code, field), (INVALID, json!("secret")), "{message}");

    let id = w.add(&s, postgres("orders"), Some(PASSWORD)).await;
    assert_eq!(w.keychain.entries.lock().unwrap().len(), 1);
    let server = w.change(&s, &id, aws).await;
    assert_eq!(server["has_secret"], false);
    assert_eq!(server["aws"], sso());
    assert_eq!(w.keychain.entries.lock().unwrap().len(), 0);
    assert_eq!(w.stored(&s, &id).get("entry"), None);
    assert!(w.rig.store().secret_leftovers().unwrap().is_empty());
}

#[tokio::test]
async fn a_database_shares_names_and_the_limit_of_twenty() {
    let mut w = world().await;
    let s = w.agent().await;
    w.add(&s, ssh("orders"), None).await;
    let params = json!({"server": postgres("Orders")});
    let (code, _, field) = w.refused(&s, params).await;
    assert_eq!((code, field), (CONFLICT, json!("name")));
    for n in 1..20 {
        w.add(&s, postgres(&format!("db{n}")), None).await;
    }
    let params = json!({"server": postgres("one-more")});
    let (code, message, _) = w.refused(&s, params).await;
    assert_eq!(code, CONFLICT);
    assert_eq!(message, "An agent has at most 20 servers.");
}

#[tokio::test(flavor = "multi_thread")]
async fn an_older_runner_gets_no_database() {
    let mut host = None;
    let mut w = world_with(|c| {
        let root = c.home.parent().unwrap().to_path_buf();
        c.ssh_binary = RemoteHost::ssh(&root);
        host = Some(RemoteHost::start(&root, "/usr/bin/false"));
    })
    .await;
    let mut host = host.unwrap();
    w.rig.add_host("box").await;
    for (version, usable) in [(None, true), (Some("0.1.22"), false)] {
        host.stop_runner().await;
        w.rig.wait_host_down("box").await;
        host.version = version.map(str::to_string);
        host.start_runner();
        w.rig.wait_host("box", "connected").await;
        let id = id_of(
            &w.rig
                .scratch(json!({"host": "box", "first_prompt": "x"}))
                .await,
        );
        let list = w.list(&id).await;
        if usable {
            assert_eq!(list["database_protocols"], json!(["postgres", "mongodb"]));
            w.add(&id, postgres("orders"), Some(PASSWORD)).await;
            continue;
        }
        assert!(list.get("database_protocols").is_none(), "{list}");
        assert!(list.get("database_howto").is_none(), "{list}");
        let params = json!({"server": postgres("orders"), "secret": PASSWORD});
        let (code, message, _) = w.refused(&id, params).await;
        assert_eq!(code, CONFLICT);
        assert_eq!(message, "Update Switchyard on box to use databases.");
        // A server it can have.
        w.add(&id, ssh("jump"), None).await;
    }
}

#[tokio::test]
async fn a_change_from_an_app_that_knows_no_databases_is_refused() {
    let mut w = world().await;
    let s = w.agent().await;
    let id = w.add(&s, under_ca("orders", CA), Some(PASSWORD)).await;
    let before = w.stored(&s, &id);
    let old = json!({"id": id, "name": "orders", "protocol": "postgres",
        "address": "elsewhere.internal", "user": "agent_ro", "auth": "password"});
    let (code, message, field) = w.refused(&s, json!({"server": old})).await;
    assert_eq!((code, field), (INVALID, json!("tls")), "{message}");
    assert_eq!(w.stored(&s, &id), before);
}

#[tokio::test]
async fn a_pinned_database_is_asked_about_its_certificate() {
    let mut w = world().await;
    let s = w.agent().await;
    let pinned = with(postgres("orders"), json!({"tls": {"mode": "pinned"}}));
    let id = w.add(&s, pinned, Some(PASSWORD)).await;
    let shown = |key: &str| json!({"key_type": "x509", "key": key});
    w.host_key(&s, &id, &attempt(), shown(CERT)).await;
    let server = w.server(&s, &id).await;
    assert_eq!(server["problem"]["text"], "Check the server's certificate.");
    let print = server["host_key"]["offered"]["fingerprint"].clone();
    let params = json!({"session_id": s, "id": id, "fingerprint": print});
    w.rig.ok("servers.accept_key", params).await;
    w.host_key(&s, &id, &attempt(), shown("MIIBanothercertifica"))
        .await;
    assert_eq!(
        w.server(&s, &id).await["problem"]["text"],
        "The server's certificate has changed. Nothing is sent to it until you accept the new \
         certificate."
    );
}
