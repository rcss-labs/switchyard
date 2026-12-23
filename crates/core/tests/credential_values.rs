//! `credentials.save` with a value: it goes to the chosen store and nowhere else. The keychain
//! and the `aws` command are fakes.

mod common;
use common::direct::config;
use common::{private_tempdir, Client};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use switchyard_core::app::{self, CoreHandle};
use switchyard_intake::{FakeHttp, HttpResponse};
use switchyard_proto::error_code;
use switchyard_secrets::{
    Broker, CommandOutput, CommandRunner, CommandSpec, KeychainBackend, KeychainError, Platform,
    Secret,
};
use switchyard_store::Store;

const VALUE: &str = "credential-value-7c2e";

/// `aws` whose SSO login has expired.
struct ExpiredAws;
impl CommandRunner for ExpiredAws {
    fn run(&self, _: &CommandSpec) -> std::io::Result<CommandOutput> {
        Ok(CommandOutput {
            code: Some(255),
            stdout: Secret::new(String::new()),
            stderr: "Error loading SSO Token".into(),
        })
    }
}

#[derive(Default)]
struct MemoryKeychain(Mutex<HashMap<(String, String), Secret>>);
impl KeychainBackend for MemoryKeychain {
    fn get(&self, service: &str, account: &str) -> Result<Option<Secret>, KeychainError> {
        let key = (service.to_string(), account.to_string());
        Ok(self.0.lock().unwrap().get(&key).cloned())
    }
    fn exists(&self, service: &str, account: &str) -> Result<bool, KeychainError> {
        self.get(service, account).map(|v| v.is_some())
    }
    fn set(&self, service: &str, account: &str, value: &Secret) -> Result<(), KeychainError> {
        let key = (service.to_string(), account.to_string());
        self.0.lock().unwrap().insert(key, value.clone());
        Ok(())
    }
    fn delete(&self, service: &str, account: &str) -> Result<(), KeychainError> {
        let key = (service.to_string(), account.to_string());
        self.0.lock().unwrap().remove(&key);
        Ok(())
    }
}

struct Rig {
    _dir: tempfile::TempDir,
    _core: CoreHandle,
    client: Client,
    keychain: Arc<MemoryKeychain>,
}

async fn rig() -> Rig {
    let dir = private_tempdir();
    std::fs::create_dir_all(dir.path().join("home")).unwrap();
    let cfg = config(dir.path());
    std::fs::create_dir_all(&cfg.data_dir).unwrap();
    let store = Arc::new(Store::open(cfg.data_dir.join("switchyard.db")).unwrap());
    let keychain = Arc::new(MemoryKeychain::default());
    let broker = Arc::new(
        Broker::new(Arc::new(ExpiredAws))
            .with_platform(Platform::MacOs)
            .with_keychain(keychain.clone()),
    );
    let http = Arc::new(FakeHttp::new(|_| HttpResponse::json(200, &json!({}))));
    let core = app::start(cfg.clone(), store, broker, http)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let client = Client::connect(&cfg.socket_path).await;
    Rig {
        _dir: dir,
        _core: core,
        client,
        keychain,
    }
}

impl Rig {
    async fn save(&mut self, extra: Value, secret: &str) -> Value {
        let mut binding = json!({"name": "api", "kind": "keychain", "reference": "",
            "ttl_seconds": 900, "env_var": "API_TOKEN"});
        for (k, v) in extra.as_object().unwrap() {
            binding[k] = v.clone();
        }
        let params = json!({"binding": binding, "secret": secret});
        self.client.call(2, "credentials.save", params).await
    }

    async fn list(&mut self) -> Value {
        self.client.call(3, "credentials.list", Value::Null).await["result"].clone()
    }

    fn stored(&self) -> Option<String> {
        let found = self.keychain.get("switchyard", "api").unwrap();
        found.map(|s| s.expose().to_string())
    }
}

#[tokio::test]
async fn a_saved_value_goes_to_the_key_store_and_is_never_returned() {
    let mut rig = rig().await;
    let saved = rig.save(json!({}), VALUE).await;
    assert_eq!(saved["result"]["name"], "api", "{saved}");
    assert_eq!(rig.stored().as_deref(), Some(VALUE));
    let listed = rig.list().await;
    assert_eq!(listed[0]["name"], "api");
    assert!(!format!("{saved}{listed}").contains(VALUE));

    // Saving again without a value leaves the stored one.
    let again = rig.save(json!({}), "").await;
    assert!(again.get("error").is_none(), "{again}");
    assert_eq!(rig.stored().as_deref(), Some(VALUE));
}

#[tokio::test]
async fn nothing_is_saved_when_the_value_cannot_be_written() {
    let mut rig = rig().await;
    let aws = json!({"kind": "aws_secrets_manager", "reference": "team/api",
        "aws_source_profile": "dev", "aws_region": "eu-west-1"});
    let failed = rig.save(aws, VALUE).await;
    assert_eq!(
        failed["error"]["code"],
        error_code::CREDENTIALS_UNAVAILABLE,
        "{failed}"
    );
    assert!(!failed.to_string().contains(VALUE));

    let other_kind = json!({"kind": "one_password", "reference": "op://v/i/f"});
    let refused = rig.save(other_kind, VALUE).await;
    assert_eq!(
        refused["error"]["code"],
        error_code::INVALID_PARAMS,
        "{refused}"
    );
    assert_eq!(rig.list().await, json!([]));
}

#[tokio::test]
async fn a_bad_binding_is_refused_before_anything_is_written() {
    let mut rig = rig().await;
    for bad in [
        json!({"env_var": "NOT A NAME"}),
        json!({"kind": "aws_secrets_manager", "reference": "a"}),
        json!({"kind": "one_password"}),
    ] {
        let refused = rig.save(bad, VALUE).await;
        assert_eq!(
            refused["error"]["code"],
            error_code::INVALID_PARAMS,
            "{refused}"
        );
    }
    assert_eq!(rig.stored(), None);
    assert_eq!(rig.list().await, json!([]));
}
