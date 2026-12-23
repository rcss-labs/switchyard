use chrono::{DateTime, Duration, Utc};
use std::collections::VecDeque;
use std::path::Path;
use std::sync::{Arc, Mutex};
use switchyard_proto::{CredentialBinding, CredentialKind, SourceKind};
use switchyard_secrets::*;

const SECRET_KEY: &str = "SUPERSECRETKEY123";
const SECRET_TOKEN: &str = "SUPERSECRETTOKEN456";

#[derive(Default)]
struct FakeKeychain {
    items: Mutex<std::collections::HashMap<(String, String), String>>,
    fail: Mutex<Option<String>>,
}
impl FakeKeychain {
    fn put(&self, service: &str, account: &str, value: &str) {
        self.items
            .lock()
            .unwrap()
            .insert((service.into(), account.into()), value.into());
    }
    fn stored(&self, service: &str, account: &str) -> Option<String> {
        self.items
            .lock()
            .unwrap()
            .get(&(service.into(), account.into()))
            .cloned()
    }
    fn fail_with(&self, message: &str) {
        *self.fail.lock().unwrap() = Some(message.into());
    }
}
impl KeychainBackend for FakeKeychain {
    fn get(&self, service: &str, account: &str) -> Result<Option<Secret>, KeychainError> {
        if let Some(m) = self.fail.lock().unwrap().clone() {
            return Err(KeychainError(m));
        }
        Ok(self.stored(service, account).map(Secret::new))
    }
    fn exists(&self, service: &str, account: &str) -> Result<bool, KeychainError> {
        self.get(service, account).map(|v| v.is_some())
    }
    fn set(&self, service: &str, account: &str, value: &Secret) -> Result<(), KeychainError> {
        if let Some(m) = self.fail.lock().unwrap().clone() {
            return Err(KeychainError(m));
        }
        self.put(service, account, value.expose());
        Ok(())
    }
    fn delete(&self, service: &str, account: &str) -> Result<(), KeychainError> {
        if let Some(m) = self.fail.lock().unwrap().clone() {
            return Err(KeychainError(m));
        }
        let key = (service.to_string(), account.to_string());
        self.items.lock().unwrap().remove(&key);
        Ok(())
    }
}

#[derive(Default)]
struct Fake {
    keychain: Arc<FakeKeychain>,
    calls: Mutex<Vec<CommandSpec>>,
    replies: Mutex<VecDeque<CommandOutput>>,
}
impl Fake {
    fn reply(&self, code: i32, stdout: &str, stderr: &str) {
        self.replies.lock().unwrap().push_back(CommandOutput {
            code: Some(code),
            stdout: Secret::new(stdout.to_string()),
            stderr: stderr.to_string(),
        });
    }
    fn calls(&self) -> Vec<CommandSpec> {
        self.calls.lock().unwrap().clone()
    }
}
impl CommandRunner for Fake {
    fn run(&self, spec: &CommandSpec) -> std::io::Result<CommandOutput> {
        self.calls.lock().unwrap().push(spec.clone());
        Ok(self
            .replies
            .lock()
            .unwrap()
            .pop_front()
            .expect("unscripted call"))
    }
}

#[derive(Clone)]
struct Clock(Arc<Mutex<DateTime<Utc>>>);
impl Clock {
    fn advance(&self, secs: i64) {
        *self.0.lock().unwrap() += Duration::seconds(secs);
    }
}

fn now0() -> DateTime<Utc> {
    "2026-01-01T00:00:00Z".parse().unwrap()
}

fn setup() -> (Arc<Fake>, Broker, Clock) {
    let fake = Arc::new(Fake::default());
    let clock = Clock(Arc::new(Mutex::new(now0())));
    let c2 = clock.clone();
    let broker = Broker::new(fake.clone())
        .with_keychain(fake.keychain.clone())
        .with_clock(Arc::new(move || *c2.0.lock().unwrap()))
        .with_platform(Platform::MacOs);
    (fake, broker, clock)
}

fn binding(kind: CredentialKind, reference: &str) -> CredentialBinding {
    CredentialBinding {
        name: "agent-readonly".into(),
        kind,
        reference: reference.into(),
        ttl_seconds: 900,
        env_var: None,
        aws_source_profile: Some("dev-sso".into()),
        aws_region: Some("eu-west-1".into()),
    }
}

fn sts_json(expiry: &str) -> String {
    format!(
        r#"{{"Credentials":{{"AccessKeyId":"AKIAEXAMPLE","SecretAccessKey":"{SECRET_KEY}","SessionToken":"tok","Expiration":"{expiry}"}}}}"#
    )
}

const ROLE: &str = "arn:aws:iam::123456789012:role/agent-readonly";

// ---- Secret ----

#[test]
fn secret_debug_is_redacted() {
    let s = Secret::new(SECRET_TOKEN.into());
    assert!(!format!("{s:?}").contains(SECRET_TOKEN));
    assert_eq!(s.expose(), SECRET_TOKEN);
}

// ---- AWS ----

#[test]
fn aws_assume_role_uses_cli_with_identity_tags_and_900s() {
    let (fake, broker, _) = setup();
    fake.reply(0, &sts_json("2026-01-01T00:15:00+00:00"), "");
    let b = binding(CredentialKind::AwsRole, ROLE);
    let creds = broker.aws_credentials(&b, "sess-1234", "pavel").unwrap();

    let calls = fake.calls();
    assert_eq!(calls.len(), 1);
    let a = &calls[0].args;
    assert_eq!(calls[0].program, "aws");
    let pos = |flag: &str| a.iter().position(|x| x == flag).unwrap();
    assert_eq!(a[pos("--profile") + 1], "dev-sso");
    assert_eq!(a[pos("--region") + 1], "eu-west-1");
    assert_eq!(a[pos("--role-arn") + 1], ROLE);
    assert_eq!(a[pos("--duration-seconds") + 1], "900");
    assert_eq!(a[pos("--source-identity") + 1], "switchyard-sess-1234");
    assert_eq!(a[pos("--role-session-name") + 1], "switchyard-sess-1234");
    let tags: serde_json::Value = serde_json::from_str(&a[pos("--tags") + 1]).unwrap();
    assert_eq!(
        tags,
        serde_json::json!([
            {"Key":"switchyard-agent","Value":"sess-1234"},
            {"Key":"switchyard-user","Value":"pavel"}
        ])
    );
    let json: serde_json::Value = serde_json::from_str(&creds.to_process_json()).unwrap();
    assert_eq!(json["Version"], 1);
    assert_eq!(json["AccessKeyId"], "AKIAEXAMPLE");
    assert_eq!(json["SecretAccessKey"], SECRET_KEY);
    assert_eq!(json["SessionToken"], "tok");
    assert_eq!(json["Expiration"], "2026-01-01T00:15:00Z");
}

#[test]
fn aws_credentials_debug_does_not_leak() {
    let (fake, broker, _) = setup();
    fake.reply(0, &sts_json("2026-01-01T00:15:00+00:00"), "");
    let creds = broker
        .aws_credentials(
            &binding(CredentialKind::AwsRole, ROLE),
            "sess-1234",
            "pavel",
        )
        .unwrap();
    assert!(!format!("{creds:?}").contains(SECRET_KEY));
}

#[test]
fn aws_credentials_cached_until_five_minutes_before_expiry() {
    let (fake, broker, clock) = setup();
    fake.reply(0, &sts_json("2026-01-01T00:15:00+00:00"), "");
    fake.reply(0, &sts_json("2026-01-01T00:30:00+00:00"), "");
    let b = binding(CredentialKind::AwsRole, ROLE);
    broker.aws_credentials(&b, "sess-1234", "pavel").unwrap();
    clock.advance(9 * 60);
    broker.aws_credentials(&b, "sess-1234", "pavel").unwrap();
    assert_eq!(fake.calls().len(), 1, "still cached at 9 min");
    clock.advance(60 + 1);
    broker.aws_credentials(&b, "sess-1234", "pavel").unwrap();
    assert_eq!(
        fake.calls().len(),
        2,
        "refreshed inside the 5 minute margin"
    );
}

#[test]
fn aws_cache_is_per_session() {
    let (fake, broker, _) = setup();
    fake.reply(0, &sts_json("2026-01-01T00:15:00+00:00"), "");
    fake.reply(0, &sts_json("2026-01-01T00:15:00+00:00"), "");
    let b = binding(CredentialKind::AwsRole, ROLE);
    broker.aws_credentials(&b, "sess-aaaa", "pavel").unwrap();
    broker.aws_credentials(&b, "sess-bbbb", "pavel").unwrap();
    assert_eq!(fake.calls().len(), 2);
}

#[test]
fn aws_rejects_bad_identity_and_arguments_without_calling_cli() {
    let (fake, broker, _) = setup();
    let b = binding(CredentialKind::AwsRole, ROLE);
    for bad in [
        "",
        "has space",
        "semi;colon",
        "com,ma",
        "new\nline",
        &"x".repeat(60),
    ] {
        assert!(broker.aws_credentials(&b, bad, "pavel").is_err(), "{bad:?}");
    }
    assert!(broker
        .aws_credentials(&b, "sess-1234", "bad user!")
        .is_err());
    let mut flag_role = b.clone();
    flag_role.reference = "--profile".into();
    assert!(broker
        .aws_credentials(&flag_role, "sess-1234", "pavel")
        .is_err());
    let mut no_profile = b.clone();
    no_profile.aws_source_profile = None;
    assert!(broker
        .aws_credentials(&no_profile, "sess-1234", "pavel")
        .is_err());
    let mut dash_profile = b.clone();
    dash_profile.aws_source_profile = Some("-x".into());
    assert!(broker
        .aws_credentials(&dash_profile, "sess-1234", "pavel")
        .is_err());
    let mut no_region = b;
    no_region.aws_region = None;
    assert!(broker
        .aws_credentials(&no_region, "sess-1234", "pavel")
        .is_err());
    assert!(fake.calls().is_empty());
}

#[test]
fn aws_expired_sso_maps_to_sso_expired() {
    let (fake, broker, _) = setup();
    fake.reply(
        255,
        "",
        "Error when retrieving token from sso: Token has expired and refresh failed",
    );
    let err = broker
        .aws_credentials(
            &binding(CredentialKind::AwsRole, ROLE),
            "sess-1234",
            "pavel",
        )
        .unwrap_err();
    assert!(matches!(err, SecretsError::SsoExpired));
}

#[test]
fn aws_malformed_output_error_does_not_echo_output() {
    let (fake, broker, _) = setup();
    fake.reply(0, &format!("{{\"Credentials\": \"{SECRET_KEY}\"}}"), "");
    let err = broker
        .aws_credentials(
            &binding(CredentialKind::AwsRole, ROLE),
            "sess-1234",
            "pavel",
        )
        .unwrap_err();
    assert!(!err.to_string().contains(SECRET_KEY));
    assert!(!format!("{err:?}").contains(SECRET_KEY));
}

#[test]
fn sso_status_valid_and_expired() {
    let (fake, broker, _) = setup();
    fake.reply(
        0,
        r#"{"Version":1,"AccessKeyId":"A","SecretAccessKey":"S","SessionToken":"T","Expiration":"2026-01-01T08:00:00+00:00"}"#,
        "",
    );
    assert_eq!(
        broker.sso_status("dev-sso").unwrap(),
        SsoStatus::Valid {
            expires_at: Some("2026-01-01T08:00:00Z".parse().unwrap())
        }
    );
    let call = &fake.calls()[0];
    assert_eq!(
        call.args[..3],
        ["configure", "export-credentials", "--profile"]
    );
    fake.reply(255, "", "Token has expired");
    assert_eq!(broker.sso_status("dev-sso").unwrap(), SsoStatus::Expired);
    assert!(broker.sso_status("--bad").is_err());
}

// ---- aws config file ----

#[test]
fn aws_config_file_uses_credential_process_for_aws_bindings_only() {
    let mut other = binding(CredentialKind::Keychain, "item");
    other.name = "kc".into();
    let out = aws_config_file(
        &[binding(CredentialKind::AwsRole, ROLE), other],
        Path::new("/opt/my apps/yard"),
        "sess-1234",
    )
    .unwrap();
    assert!(out.contains("[profile agent-readonly]"));
    assert!(out.contains(
        "credential_process = '/opt/my apps/yard' creds aws --session sess-1234 --binding agent-readonly"
    ));
    assert!(out.contains("region = eu-west-1"));
    assert!(!out.contains("kc"));
    assert!(
        !out.contains("dev-sso"),
        "personal profile must not be exposed"
    );
}

#[test]
fn aws_config_file_rejects_injection() {
    let b = binding(CredentialKind::AwsRole, ROLE);
    assert!(aws_config_file(
        std::slice::from_ref(&b),
        Path::new("/y"),
        "s\n[profile evil]"
    )
    .is_err());
    assert!(aws_config_file(std::slice::from_ref(&b), Path::new("/y'\nx"), "sess-1234").is_err());
    let mut bad = b;
    bad.name = "a]\ncredential_process = evil".into();
    assert!(aws_config_file(&[bad], Path::new("/y"), "sess-1234").is_err());
}

// ---- git ----

fn git_broker() -> (Arc<Fake>, Broker) {
    let (fake, broker, _) = setup();
    let mut b = binding(CredentialKind::Keychain, "github-token");
    b.name = "gh".into();
    let broker = broker.with_git_hosts(vec![GitHostGrant {
        host: "github.com".into(),
        username: "x-access-token".into(),
        binding: b,
    }]);
    (fake, broker)
}

#[test]
fn git_get_answers_for_exact_https_host() {
    let (fake, broker) = git_broker();
    fake.keychain
        .put("switchyard", "github-token", SECRET_TOKEN);
    let out = broker
        .git_credential("get", "protocol=https\nhost=github.com\npath=a/b\n\n")
        .unwrap();
    assert_eq!(
        out,
        format!("username=x-access-token\npassword={SECRET_TOKEN}\n\n")
    );
}

#[test]
fn git_get_refuses_other_hosts_protocols_and_ambiguity() {
    let (fake, broker) = git_broker();
    for input in [
        "protocol=https\nhost=evil.com\n\n",
        "protocol=https\nhost=github.com.evil.com\n\n",
        "protocol=https\nhost=evilgithub.com\n\n",
        "protocol=https\nhost=github.com@evil.com\n\n",
        "protocol=https\nhost=github.com:8443\n\n",
        "protocol=http\nhost=github.com\n\n",
        "protocol=ssh\nhost=github.com\n\n",
        "host=github.com\n\n",
        "protocol=https\n\n",
        "protocol=https\nhost=github.com\nhost=evil.com\n\n",
        "protocol=https\nhost=evil.com\nhost=github.com\n\n",
    ] {
        assert_eq!(
            broker.git_credential("get", input).unwrap(),
            "",
            "{input:?}"
        );
    }
    assert!(fake.calls().is_empty());
}

#[test]
fn git_store_and_erase_are_noops() {
    let (fake, broker) = git_broker();
    let input = format!("protocol=https\nhost=github.com\npassword={SECRET_TOKEN}\n\n");
    assert_eq!(broker.git_credential("store", &input).unwrap(), "");
    assert_eq!(broker.git_credential("erase", &input).unwrap(), "");
    assert!(fake.calls().is_empty());
}

#[test]
fn git_unknown_operation_is_error() {
    let (_f, broker) = git_broker();
    assert!(broker.git_credential("frobnicate", "").is_err());
}

#[test]
fn git_host_match_is_case_insensitive() {
    let (fake, broker) = git_broker();
    fake.keychain.put("switchyard", "github-token", "tok");
    let out = broker
        .git_credential("get", "protocol=https\nhost=GitHub.com\n\n")
        .unwrap();
    assert!(out.contains("password=tok"));
}

// ---- resolve ----

const OP_TOKEN: &str = "ops_SERVICEACCOUNTTOKEN789";

#[test]
fn resolve_one_password_uses_service_account_token_in_env_only() {
    let (fake, broker, _) = setup();
    fake.keychain
        .put("switchyard-connector", "op-service-account", OP_TOKEN);
    fake.reply(0, SECRET_TOKEN, "");
    let s = broker
        .resolve(&binding(
            CredentialKind::OnePassword,
            "op://Agents/item/password",
        ))
        .unwrap();
    assert_eq!(s.expose(), SECRET_TOKEN);
    let calls = fake.calls();
    assert_eq!(calls.len(), 1, "only `op` is spawned");
    let c = &calls[0];
    assert_eq!(c.program, "op");
    assert_eq!(
        c.args,
        ["read", "--no-newline", "op://Agents/item/password"]
    );
    assert!(c.args.iter().all(|a| !a.contains(OP_TOKEN)));
    assert_eq!(c.env_set.len(), 1);
    assert_eq!(c.env_set[0].0, "OP_SERVICE_ACCOUNT_TOKEN");
    assert_eq!(c.env_set[0].1.expose(), OP_TOKEN);
    for prefix in ["OP_SESSION_", "OP_CONNECT_", "OP_ACCOUNT"] {
        assert!(
            c.env_remove_prefixes.iter().any(|p| p == prefix),
            "{prefix}"
        );
    }
    assert!(
        !format!("{c:?}").contains(OP_TOKEN),
        "Debug redacts env values"
    );
}

#[test]
fn resolve_one_password_without_token_never_runs_op() {
    let (fake, broker, _) = setup();
    let err = broker
        .resolve(&binding(
            CredentialKind::OnePassword,
            "op://Agents/item/password",
        ))
        .unwrap_err();
    assert!(matches!(err, SecretsError::NotConfigured(_)));
    assert!(fake.calls().iter().all(|c| c.program != "op"));
}

#[test]
fn resolve_one_password_rejects_non_op_reference() {
    let (fake, broker, _) = setup();
    assert!(broker
        .resolve(&binding(CredentialKind::OnePassword, "--out-file=/etc/x"))
        .is_err());
    assert!(fake.calls().is_empty());
}

#[test]
fn op_service_account_token_get_and_set_use_connector_store() {
    let (fake, broker, _) = setup();
    broker
        .set_op_service_account_token(Secret::new(OP_TOKEN.into()))
        .unwrap();
    assert_eq!(
        fake.keychain
            .stored("switchyard-connector", "op-service-account")
            .as_deref(),
        Some(OP_TOKEN)
    );
    assert_eq!(
        broker.op_service_account_token().unwrap().unwrap().expose(),
        OP_TOKEN
    );
}

#[test]
fn resolve_keychain_reads_in_process_without_spawning() {
    let (fake, broker, _) = setup();
    fake.keychain.put("switchyard", "my-item", SECRET_TOKEN);
    let s = broker
        .resolve(&binding(CredentialKind::Keychain, "my-item"))
        .unwrap();
    assert_eq!(s.expose(), SECRET_TOKEN);
    assert!(fake.calls().is_empty(), "no `security` CLI");
    assert!(matches!(
        broker.resolve(&binding(CredentialKind::Keychain, "absent")),
        Err(SecretsError::NotFound)
    ));
}

#[test]
fn resolve_kwallet_uses_kwallet_query() {
    let (fake, broker, _) = setup();
    fake.reply(0, &format!("{SECRET_TOKEN}\n"), "");
    let s = broker
        .resolve(&binding(CredentialKind::Kwallet, "my-item"))
        .unwrap();
    assert_eq!(s.expose(), SECRET_TOKEN);
    let c = &fake.calls()[0];
    assert_eq!(c.program, "kwallet-query");
    assert_eq!(c.args, ["-f", "switchyard", "-r", "my-item", "kdewallet"]);
}

#[test]
fn resolve_failure_error_has_no_output() {
    let (fake, broker, _) = setup();
    fake.keychain
        .put("switchyard-connector", "op-service-account", OP_TOKEN);
    fake.reply(1, SECRET_TOKEN, "boom");
    let err = broker
        .resolve(&binding(
            CredentialKind::OnePassword,
            "op://Agents/item/password",
        ))
        .unwrap_err();
    assert!(!err.to_string().contains(SECRET_TOKEN));
}

#[test]
fn resolve_env_and_aws_role() {
    let (_f, broker, _) = setup();
    let broker = broker.with_env_lookup(Arc::new(|k| (k == "MY_KEY").then(|| SECRET_TOKEN.into())));
    let s = broker
        .resolve(&binding(CredentialKind::Env, "MY_KEY"))
        .unwrap();
    assert_eq!(s.expose(), SECRET_TOKEN);
    assert!(broker
        .resolve(&binding(CredentialKind::Env, "OTHER"))
        .is_err());
    assert!(broker
        .resolve(&binding(CredentialKind::AwsRole, ROLE))
        .is_err());
}

// ---- connector tokens ----

#[test]
fn connector_token_macos_get_set_and_not_found() {
    let (fake, broker, _) = setup();
    assert!(broker.connector_token(SourceKind::Jira).unwrap().is_none());
    broker
        .set_connector_token(SourceKind::Jira, Secret::new("p\u{e4}ss\nw\u{2713}".into()))
        .unwrap();
    assert_eq!(
        fake.keychain
            .stored("switchyard-connector", "jira")
            .as_deref(),
        Some("p\u{e4}ss\nw\u{2713}")
    );
    let t = broker.connector_token(SourceKind::Jira).unwrap().unwrap();
    assert_eq!(t.expose(), "p\u{e4}ss\nw\u{2713}");
    assert!(
        fake.calls().is_empty(),
        "no `security` CLI, so no value in argv"
    );
}

#[test]
fn keychain_denied_or_cancelled_is_unavailable_not_not_found() {
    let (fake, broker, _) = setup();
    fake.keychain
        .fail_with("user cancelled the keychain prompt");
    match broker.connector_token(SourceKind::Jira).unwrap_err() {
        SecretsError::StoreUnavailable { store, detail } => {
            assert_eq!(store, "keychain");
            assert!(detail.contains("cancelled"), "{detail}");
        }
        other => panic!("{other:?}"),
    }
    assert!(matches!(
        broker.set_connector_token(SourceKind::Jira, Secret::new("x".into())),
        Err(SecretsError::StoreUnavailable { .. })
    ));
    assert!(matches!(
        broker.resolve(&binding(CredentialKind::Keychain, "i")),
        Err(SecretsError::StoreUnavailable { .. })
    ));
}

#[test]
fn connector_token_linux_uses_kwallet_with_stdin_write() {
    let (fake, broker, _) = setup();
    let broker = broker.with_platform(Platform::KWallet);
    fake.reply(0, &format!("{SECRET_TOKEN}\n"), "");
    assert!(broker.connector_token(SourceKind::Jira).unwrap().is_some());
    assert_eq!(
        fake.calls()[0].args,
        ["-f", "switchyard-connector", "-r", "jira", "kdewallet"]
    );
    fake.reply(0, "", "");
    broker
        .set_connector_token(SourceKind::Jira, Secret::new(SECRET_TOKEN.into()))
        .unwrap();
    let c = &fake.calls()[1];
    assert_eq!(c.program, "kwallet-query");
    assert_eq!(
        c.args,
        ["-f", "switchyard-connector", "-w", "jira", "kdewallet"]
    );
    assert_eq!(c.stdin.as_ref().unwrap().expose(), SECRET_TOKEN);
}

// ---- real runner ----

#[test]
fn system_runner_passes_stdin_and_captures() {
    let out = SystemRunner
        .run(&CommandSpec::new("cat", vec![]).with_stdin(Secret::new("hello".into())))
        .unwrap();
    assert_eq!(out.stdout.expose(), "hello");
    assert!(out.success());
}

#[test]
fn system_runner_times_out() {
    let spec = CommandSpec::new("sleep", vec!["5".into()])
        .with_timeout(std::time::Duration::from_millis(200));
    let err = SystemRunner.run(&spec).unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::TimedOut);
}

#[test]
fn system_runner_sets_and_removes_env() {
    std::env::set_var("SWY_TEST_STRIP_ME", "ambient");
    let spec = CommandSpec::new("env", vec![])
        .with_env("SWY_TEST_SET", Secret::new("injected".into()))
        .without_env_prefix("SWY_TEST_STRIP");
    let out = SystemRunner.run(&spec).unwrap();
    assert!(out.stdout.expose().contains("SWY_TEST_SET=injected"));
    assert!(!out.stdout.expose().contains("SWY_TEST_STRIP_ME"));
}

// ---- Linux store selection and Secret Service ----

#[test]
fn linux_platform_detection() {
    let kde = Some("KDE");
    assert_eq!(Platform::detect_linux(kde, true), Platform::KWallet);
    assert_eq!(
        Platform::detect_linux(Some("plasma:KDE"), true),
        Platform::KWallet
    );
    assert_eq!(Platform::detect_linux(Some("kde"), true), Platform::KWallet);
    assert_eq!(Platform::detect_linux(kde, false), Platform::SecretService);
    assert_eq!(
        Platform::detect_linux(Some("ubuntu:GNOME"), true),
        Platform::SecretService
    );
    assert_eq!(
        Platform::detect_linux(Some("KDEish"), true),
        Platform::SecretService
    );
    assert_eq!(Platform::detect_linux(None, true), Platform::SecretService);
}

fn ss_broker() -> (Arc<Fake>, Broker) {
    let (fake, broker, _) = setup();
    (fake, broker.with_platform(Platform::SecretService))
}

#[test]
fn secret_service_lookup_and_not_found() {
    let (fake, broker) = ss_broker();
    fake.reply(0, SECRET_TOKEN, "");
    let t = broker.connector_token(SourceKind::Jira).unwrap().unwrap();
    assert_eq!(t.expose(), SECRET_TOKEN);
    let c = &fake.calls()[0];
    assert_eq!(c.program, "secret-tool");
    assert_eq!(
        c.args,
        [
            "lookup",
            "service",
            "switchyard-connector",
            "account",
            "jira"
        ]
    );
    // no match: exit 1 with nothing on stderr; fallback store is also asked and misses
    fake.reply(1, "", "");
    fake.reply(0, "b false\n", ""); // default collection exists and is unlocked
    fake.reply(1, "", ""); // fallback store (kwallet) also has nothing
    assert!(broker.connector_token(SourceKind::Slack).unwrap().is_none());
    let calls = fake.calls();
    assert_eq!(calls[2].program, "busctl");
    assert_eq!(
        calls[2].args,
        [
            "--user",
            "get-property",
            "org.freedesktop.secrets",
            "/org/freedesktop/secrets/aliases/default",
            "org.freedesktop.Secret.Collection",
            "Locked"
        ]
    );
}

#[test]
fn secret_service_locked_or_missing_store_is_an_error_not_not_found() {
    let (fake, broker) = ss_broker();
    fake.reply(
        1,
        "",
        "secret-tool: Cannot autolaunch D-Bus without X11 $DISPLAY",
    );
    let err = broker.connector_token(SourceKind::Jira).unwrap_err();
    assert!(
        matches!(err, SecretsError::StoreUnavailable { .. }),
        "{err:?}"
    );
    assert_eq!(
        fake.calls().len(),
        1,
        "no fallback after an unavailable primary store"
    );
}

#[test]
fn secret_service_store_keeps_value_on_stdin_only() {
    let (fake, broker) = ss_broker();
    fake.reply(0, "", "");
    broker
        .set_connector_token(SourceKind::Github, Secret::new(SECRET_TOKEN.into()))
        .unwrap();
    let c = &fake.calls()[0];
    assert_eq!(c.program, "secret-tool");
    assert_eq!(
        c.args,
        [
            "store",
            "--label=Switchyard github",
            "service",
            "switchyard-connector",
            "account",
            "github"
        ]
    );
    assert_eq!(c.stdin.as_ref().unwrap().expose(), SECRET_TOKEN);
    assert!(c.args.iter().all(|a| !a.contains(SECRET_TOKEN)));
    fake.reply(
        1,
        "",
        "secret-tool: Cannot create an item in a locked collection",
    );
    let err = broker
        .set_connector_token(SourceKind::Github, Secret::new(SECRET_TOKEN.into()))
        .unwrap_err();
    assert!(matches!(err, SecretsError::StoreUnavailable { .. }));
    assert!(!err.to_string().contains(SECRET_TOKEN));
}

#[test]
fn reads_fall_back_to_the_other_linux_store_when_primary_has_no_entry() {
    let (fake, broker) = ss_broker();
    fake.reply(1, "", ""); // secret-service: no match
    fake.reply(0, "b false\n", ""); // collection unlocked
    fake.reply(0, &format!("{SECRET_TOKEN}\n"), ""); // kwallet: has it
    let t = broker.connector_token(SourceKind::Jira).unwrap().unwrap();
    assert_eq!(t.expose(), SECRET_TOKEN);
    let calls = fake.calls();
    assert_eq!(calls[0].program, "secret-tool");
    assert_eq!(calls[2].program, "kwallet-query");
}

#[test]
fn resolve_secret_service_kind_ignores_platform() {
    let (fake, broker, _) = setup(); // MacOs platform
    fake.reply(0, SECRET_TOKEN, "");
    let s = broker
        .resolve(&binding(CredentialKind::SecretService, "my-item"))
        .unwrap();
    assert_eq!(s.expose(), SECRET_TOKEN);
    assert_eq!(
        fake.calls()[0].args,
        ["lookup", "service", "switchyard", "account", "my-item"]
    );
    fake.reply(1, "", "");
    fake.reply(0, "b false\n", "");
    let err = broker
        .resolve(&binding(CredentialKind::SecretService, "missing"))
        .unwrap_err();
    assert!(matches!(err, SecretsError::NotFound));
}

#[test]
fn secret_service_kind_wire_value() {
    assert_eq!(
        serde_json::to_string(&CredentialKind::SecretService).unwrap(),
        "\"secret_service\""
    );
}

#[test]
fn secret_service_no_entry_in_locked_collection_is_unavailable() {
    let (fake, broker) = ss_broker();
    fake.reply(1, "", "");
    fake.reply(0, "b true\n", "");
    let err = broker.connector_token(SourceKind::Jira).unwrap_err();
    match err {
        SecretsError::StoreUnavailable { store, detail } => {
            assert_eq!(store, "secret-service");
            assert!(detail.contains("locked"), "{detail}");
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(
        fake.calls().len(),
        2,
        "no fallback for an unavailable store"
    );
}

#[test]
fn secret_service_no_entry_without_default_collection_is_unavailable() {
    let (fake, broker) = ss_broker();
    fake.reply(1, "", "");
    fake.reply(
        1,
        "",
        "Failed to get property Locked: Object does not exist",
    );
    let err = broker.connector_token(SourceKind::Jira).unwrap_err();
    match err {
        SecretsError::StoreUnavailable { detail, .. } => {
            assert!(detail.contains("default keyring"), "{detail}")
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn kwallet_missing_wallet_is_unavailable_with_hint() {
    let (fake, broker, _) = setup();
    let broker = broker.with_platform(Platform::KWallet);
    fake.reply(1, "", "Wallet kdewallet not found");
    match broker.connector_token(SourceKind::Jira).unwrap_err() {
        SecretsError::StoreUnavailable { store, detail } => {
            assert_eq!(store, "kwallet");
            assert!(
                detail.contains("SWITCHYARD_SECRET_STORE=secret-service"),
                "{detail}"
            );
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_new_broker_has_no_keychain_until_one_is_chosen() {
    let broker = Broker::new(Arc::new(NoCommands)).with_platform(Platform::MacOs);
    assert!(matches!(
        broker.op_service_account_token(),
        Err(SecretsError::StoreUnavailable { .. })
    ));
}

struct NoCommands;
impl CommandRunner for NoCommands {
    fn run(&self, spec: &CommandSpec) -> std::io::Result<CommandOutput> {
        panic!("no command expected: {}", spec.program)
    }
}

// ---- AWS Secrets Manager ----

const VALUE: &str = "pa55-\"word\"\n\u{e4}";

fn asm(reference: &str) -> CredentialBinding {
    binding(CredentialKind::AwsSecretsManager, reference)
}

fn secret_string(value: &str) -> String {
    serde_json::json!({"Name": "n", "SecretString": value}).to_string()
}

fn stdin_text(call: &CommandSpec) -> &str {
    call.stdin.as_ref().unwrap().expose()
}

/// Seen with aws 2.34.4: it takes the value of `--secret-string` from stdin as it is, and refuses
/// `--cli-input-json` from there.
fn write_argv<'a>(command: &'a str, id: [&'a str; 2]) -> Vec<&'a str> {
    let mut args = argv(command);
    args.extend(id);
    args.extend(["--secret-string", "file:///dev/stdin", "--output", "json"]);
    args
}

fn argv(command: &str) -> Vec<&str> {
    let mut args = vec!["secretsmanager", command, "--profile", "dev-sso"];
    args.extend(["--region", "eu-west-1"]);
    args
}

#[test]
fn secrets_manager_reads_the_secret_with_the_bindings_profile_and_region() {
    let (fake, broker, _) = setup();
    fake.reply(0, &secret_string(VALUE), "");
    let s = broker.resolve(&asm("team/token")).unwrap();
    assert_eq!(s.expose(), VALUE);
    let c = &fake.calls()[0];
    assert_eq!(c.program, "aws");
    let mut expected = argv("get-secret-value");
    expected.extend(["--secret-id", "team/token", "--output", "json"]);
    assert_eq!(c.args, expected);
}

#[test]
fn secrets_manager_picks_one_key_and_defaults_to_the_credentials_name() {
    let (fake, broker, _) = setup();
    fake.reply(0, &secret_string(r#"{"user":"u","port":5432}"#), "");
    assert_eq!(broker.resolve(&asm("db#port")).unwrap().expose(), "5432");
    assert!(fake.calls()[0].args.contains(&"db".to_string()));

    fake.reply(0, &secret_string("v"), "");
    broker.resolve(&asm("")).unwrap();
    assert!(fake.calls()[1].args.contains(&"agent-readonly".to_string()));

    fake.reply(0, &secret_string(r#"{"user":"u"}"#), "");
    assert!(matches!(
        broker.resolve(&asm("db#absent")),
        Err(SecretsError::NotFound)
    ));
    fake.reply(0, &secret_string(SECRET_TOKEN), "");
    let err = broker.resolve(&asm("db#user")).unwrap_err();
    assert!(matches!(err, SecretsError::InvalidInput(_)), "{err:?}");
    assert!(!err.to_string().contains(SECRET_TOKEN));
}

#[test]
fn secrets_manager_expired_sso_and_missing_secret_are_told_apart() {
    let (fake, broker, _) = setup();
    fake.reply(
        255,
        "",
        "Error loading SSO Token: Token for x does not exist",
    );
    assert!(matches!(
        broker.resolve(&asm("a")),
        Err(SecretsError::SsoExpired)
    ));
    fake.reply(
        254,
        "",
        "An error occurred (ResourceNotFoundException) when calling the GetSecretValue operation",
    );
    assert!(matches!(
        broker.resolve(&asm("a")),
        Err(SecretsError::NotFound)
    ));
    fake.reply(255, "", "Token has expired and refresh failed");
    assert!(matches!(
        broker.save_secret(&asm("a"), Secret::new(VALUE.into())),
        Err(SecretsError::SsoExpired)
    ));
}

#[test]
fn secrets_manager_saves_through_stdin_putting_or_creating() {
    let (fake, broker, _) = setup();
    fake.reply(0, "{}", "");
    broker
        .save_secret(&asm("team/token"), Secret::new(VALUE.into()))
        .unwrap();
    let put = fake.calls()[0].clone();
    let expected = write_argv("put-secret-value", ["--secret-id", "team/token"]);
    assert_eq!(put.args, expected);
    assert_eq!(stdin_text(&put), VALUE);

    fake.reply(
        254,
        "",
        "An error occurred (ResourceNotFoundException) when calling the PutSecretValue operation",
    );
    fake.reply(0, "{}", "");
    broker
        .save_secret(&asm(""), Secret::new(VALUE.into()))
        .unwrap();
    let create = fake.calls()[2].clone();
    let expected = write_argv("create-secret", ["--name", "agent-readonly"]);
    assert_eq!(create.args, expected);
    assert_eq!(stdin_text(&create), VALUE);
    assert!(fake
        .calls()
        .iter()
        .all(|c| !c.args.iter().any(|a| a.contains("pa55"))));
}

#[test]
fn saving_one_key_keeps_the_other_keys_of_the_secret() {
    let (fake, broker, _) = setup();
    fake.reply(0, &secret_string(r#"{"user":"u","password":"old"}"#), "");
    fake.reply(0, "{}", "");
    broker
        .save_secret(&asm("db#password"), Secret::new("new".into()))
        .unwrap();
    let put = fake.calls()[1].clone();
    assert!(put.args.contains(&"db".to_string()));
    let value: serde_json::Value = serde_json::from_str(stdin_text(&put)).unwrap();
    assert_eq!(value, serde_json::json!({"user": "u", "password": "new"}));

    // The other values stay as they are written, also numbers a float cannot hold.
    let numbers = r#"{"id":12345678901234567890123,"version":1.10}"#;
    fake.reply(0, &secret_string(numbers), "");
    fake.reply(0, "{}", "");
    broker
        .save_secret(&asm("db#password"), Secret::new("new".into()))
        .unwrap();
    assert_eq!(
        stdin_text(&fake.calls()[3]),
        r#"{"id":12345678901234567890123,"password":"new","version":1.10}"#
    );

    // A secret that is not a JSON object is not overwritten.
    fake.reply(0, &secret_string("plain"), "");
    assert!(broker
        .save_secret(&asm("db#password"), Secret::new("new".into()))
        .is_err());
    assert_eq!(fake.calls().len(), 5);
}

#[test]
fn secrets_manager_write_errors_never_carry_the_value() {
    let (fake, broker, _) = setup();
    fake.reply(255, "", &format!("Invalid JSON received: {SECRET_TOKEN}"));
    let err = broker
        .save_secret(&asm("a"), Secret::new(SECRET_TOKEN.into()))
        .unwrap_err();
    assert!(!format!("{err} {err:?}").contains(SECRET_TOKEN));
}

// ---- saving into the key stores ----

#[test]
fn a_saved_keychain_value_is_read_back_and_stays_apart_from_connector_tokens() {
    let (fake, broker, _) = setup();
    let mut b = binding(CredentialKind::Keychain, "");
    b.name = "jira".into();
    broker
        .save_secret(&b, Secret::new(SECRET_TOKEN.into()))
        .unwrap();
    assert_eq!(
        fake.keychain.stored("switchyard", "jira").as_deref(),
        Some(SECRET_TOKEN)
    );
    assert!(broker.connector_token(SourceKind::Jira).unwrap().is_none());
    assert_eq!(broker.resolve(&b).unwrap().expose(), SECRET_TOKEN);
}

#[test]
fn saving_into_kwallet_and_secret_service_uses_stdin() {
    for (kind, program, args) in [
        (
            CredentialKind::Kwallet,
            "kwallet-query",
            vec!["-f", "switchyard", "-w", "my-item", "kdewallet"],
        ),
        (
            CredentialKind::SecretService,
            "secret-tool",
            vec![
                "store",
                "--label=Switchyard my-item",
                "service",
                "switchyard",
                "account",
                "my-item",
            ],
        ),
    ] {
        let (fake, broker, _) = setup();
        fake.reply(0, "", "");
        broker
            .save_secret(&binding(kind, "my-item"), Secret::new(SECRET_TOKEN.into()))
            .unwrap();
        let c = &fake.calls()[0];
        assert_eq!(c.program, program);
        assert_eq!(c.args, args);
        assert_eq!(c.stdin.as_ref().unwrap().expose(), SECRET_TOKEN);
    }
}

#[test]
fn other_kinds_cannot_have_a_value_saved() {
    let (fake, broker, _) = setup();
    for (kind, reference) in [
        (CredentialKind::AwsRole, ROLE),
        (CredentialKind::OnePassword, "op://v/i/f"),
        (CredentialKind::Env, "HOME"),
    ] {
        assert!(matches!(
            broker.save_secret(&binding(kind, reference), Secret::new("x".into())),
            Err(SecretsError::InvalidInput(_))
        ));
    }
    assert!(fake.calls().is_empty());
}

// ---- deleting connector tokens ----

#[test]
fn deleting_a_connector_token_on_macos_removes_the_keychain_item() {
    let (fake, broker, _) = setup();
    fake.keychain
        .put("switchyard-connector", "github", SECRET_TOKEN);
    fake.keychain
        .put("switchyard-connector", "op-service-account", SECRET_TOKEN);
    broker.delete_connector_token(SourceKind::Github).unwrap();
    assert!(broker
        .connector_token(SourceKind::Github)
        .unwrap()
        .is_none());
    broker.delete_op_service_account_token().unwrap();
    assert!(broker.op_service_account_token().unwrap().is_none());
    fake.keychain.fail_with("denied");
    assert!(broker.delete_connector_token(SourceKind::Github).is_err());
}

#[test]
fn deleting_from_the_secret_service_clears_it_and_the_wallet() {
    let (fake, broker) = ss_broker();
    fake.reply(0, SECRET_TOKEN, ""); // lookup: there
    fake.reply(0, "", ""); // clear
    fake.reply(0, &format!("{SECRET_TOKEN}\n"), ""); // fallback wallet has an older one
    fake.reply(0, "", ""); // wallet overwritten with nothing
    broker.delete_connector_token(SourceKind::Jira).unwrap();
    let calls = fake.calls();
    assert_eq!(
        calls[1].args,
        [
            "clear",
            "service",
            "switchyard-connector",
            "account",
            "jira"
        ]
    );
    assert_eq!(calls[3].program, "kwallet-query");
    assert!(calls[3].stdin.as_ref().unwrap().is_empty());
}

#[test]
fn a_secret_service_that_does_not_clear_is_an_error() {
    let (fake, broker) = ss_broker();
    fake.reply(0, SECRET_TOKEN, "");
    fake.reply(1, "", "cannot reach the keyring");
    let error = broker.delete_connector_token(SourceKind::Jira).unwrap_err();
    assert!(!error.to_string().contains(SECRET_TOKEN));
}

/// `kwallet-query` cannot remove an entry: its value is erased, and an empty one is no token.
#[test]
fn deleting_from_kwallet_erases_the_value() {
    let (fake, broker, _) = setup();
    let broker = broker.with_platform(Platform::KWallet);
    fake.reply(0, "", ""); // write
    fake.reply(1, "", "Failed"); // fallback store has nothing to say
    broker.delete_connector_token(SourceKind::Jira).unwrap();
    let write = &fake.calls()[0];
    assert_eq!(
        write.args,
        ["-f", "switchyard-connector", "-w", "jira", "kdewallet"]
    );
    assert!(write.stdin.as_ref().unwrap().is_empty());
    fake.reply(0, "\n", ""); // read: the empty entry
    fake.reply(1, "", ""); // fallback lookup
    fake.reply(0, "b false\n", "");
    assert!(broker.connector_token(SourceKind::Jira).unwrap().is_none());
}

// ---- checking a 1Password service account token ----

const VAULTS: &str = r#"[{"id":"a","name":"Agents"},{"id":"b","name":"Other"}]"#;

fn op_check(broker: &Broker) -> Result<usize, OpCheckError> {
    broker.op_vault_count(
        &Secret::new(SECRET_TOKEN.into()),
        std::time::Duration::from_secs(7),
    )
}

#[test]
fn op_is_asked_for_the_vaults_with_the_token_in_its_environment() {
    let (fake, broker, _) = setup();
    fake.reply(0, VAULTS, "");
    assert_eq!(op_check(&broker), Ok(2));
    let call = &fake.calls()[0];
    assert_eq!(call.program, "op");
    assert_eq!(call.args, ["vault", "list", "--format", "json"]);
    assert_eq!(call.env_set[0].0, "OP_SERVICE_ACCOUNT_TOKEN");
    assert_eq!(call.env_set[0].1.expose(), SECRET_TOKEN);
    assert_eq!(call.timeout, std::time::Duration::from_secs(7));
    assert!(call.env_remove_prefixes.iter().any(|p| p == "OP_SESSION_"));
}

#[test]
fn only_what_1password_says_about_the_token_is_a_refusal() {
    let (fake, broker, _) = setup();
    for said in [
        "failed to DecodeSACredentials: illegal base64 data",
        "failed to DeserializeServiceAccountAuthToken, unrecognized auth type",
        "invalid service account token, please make sure you provide a valid one",
        "service account token is invalid: it did not contain device uuid",
        "Signin credentials are not compatible with the provided user auth from server",
        "error initializing client: Service Account Deleted",
        "[ERROR] (401) Unauthorized",
    ] {
        fake.reply(1, "", &format!("[ERROR] {said} {SECRET_TOKEN}"));
        assert_eq!(op_check(&broker), Err(OpCheckError::Refused), "{said}");
    }
}

#[test]
fn any_other_failure_of_op_is_unreachable_with_a_short_reason() {
    let (fake, broker, _) = setup();
    for (code, out, err) in [
        (
            1,
            "",
            "Get \"https://x.1password.com\": dial tcp: lookup x: no such host",
        ),
        (1, "", "[ERROR] (500) Internal Server Error, vault Payroll"),
        (6, "", "something new"),
        (0, "not json", ""),
    ] {
        fake.reply(code, out, err);
        let Err(OpCheckError::Unreachable(why)) = op_check(&broker) else {
            panic!("{err}{out}");
        };
        assert!(!why.is_empty() && why.len() < 80, "{why}");
        assert!(!why.contains("Payroll"), "{why}");
    }
}

struct Failing(std::io::ErrorKind);
impl CommandRunner for Failing {
    fn run(&self, _: &CommandSpec) -> std::io::Result<CommandOutput> {
        Err(self.0.into())
    }
}

#[test]
fn a_missing_op_is_no_refusal() {
    let broker = Broker::new(Arc::new(Failing(std::io::ErrorKind::NotFound)));
    assert_eq!(op_check(&broker), Err(OpCheckError::NotInstalled));
    let broker = Broker::new(Arc::new(Failing(std::io::ErrorKind::TimedOut)));
    assert!(matches!(
        op_check(&broker),
        Err(OpCheckError::Unreachable(_))
    ));
}

#[test]
fn a_token_left_in_the_second_store_is_reported() {
    let (fake, broker) = ss_broker();
    fake.reply(0, SECRET_TOKEN, ""); // lookup: there
    fake.reply(0, "", ""); // clear
    fake.reply(0, &format!("{SECRET_TOKEN}\n"), ""); // the wallet has one too
    fake.reply(1, "", "Failed to write"); // and cannot be written
    let error = broker.delete_connector_token(SourceKind::Jira).unwrap_err();
    assert!(!error.to_string().contains(SECRET_TOKEN));
}
