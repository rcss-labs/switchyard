//! The token of RDS, with `tests/fixtures/fake-aws.sh` as `aws`. Never a real one, never `~/.aws`.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};
use switchyard_proto::AwsLogin;
use yard::query::aws::{token, token_within, AwsFailed};

/// The tests set variables of the whole process.
static ENVIRONMENT: Mutex<()> = Mutex::new(());

const ADDRESS: &str = "orders.abc.eu-west-1.rds.amazonaws.com";

/// A HOME of its own, with the stand-in as `aws` and an SSO profile.
struct Home {
    dir: tempfile::TempDir,
    _held: MutexGuard<'static, ()>,
}

fn home() -> Home {
    let held = ENVIRONMENT.lock().unwrap_or_else(PoisonError::into_inner);
    let dir = tempfile::tempdir().unwrap();
    let fake = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/fake-aws.sh");
    std::env::set_var("HOME", dir.path());
    std::env::set_var("SWITCHYARD_AWS", fake);
    std::env::remove_var("AWS_CONFIG_FILE");
    std::fs::create_dir(dir.path().join(".aws")).unwrap();
    let home = Home { dir, _held: held };
    home.profile("sso_session = work\n");
    std::fs::write(home.path("role"), "Reader").unwrap();
    home
}

/// The profile `shop` with the account it signs in to and the given lines.
fn section(lines: &str) -> String {
    format!("[profile shop]\nsso_account_id = 111111111111\nsso_role_name = Reader\n{lines}")
}

impl Home {
    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }
    fn profile(&self, lines: &str) {
        std::fs::write(self.path(".aws/config"), section(lines)).unwrap();
    }
    fn behaves(&self, how: &str) {
        std::fs::write(self.path("behave"), how).unwrap();
    }
    fn read(&self, name: &str) -> String {
        std::fs::read_to_string(self.path(name)).unwrap_or_default()
    }
    /// The arguments of each call.
    fn calls(&self) -> Vec<Vec<String>> {
        self.read("args")
            .split_terminator(";;\n")
            .map(|call| call.lines().map(String::from).collect())
            .collect()
    }
}

fn login() -> AwsLogin {
    AwsLogin {
        profile: "shop".into(),
        region: "eu-west-1".into(),
    }
}

fn ask() -> Result<String, AwsFailed> {
    token(&login(), ADDRESS, 5432, "agent_ro").map(|t| t.expose().to_string())
}

#[test]
fn the_token_is_asked_with_each_value_as_one_argument() {
    let home = home();
    let user = "-x; touch $HOME/ran";
    let token = token(&login(), ADDRESS, 5433, user).unwrap();
    assert_eq!(
        token.expose(),
        "db.example:5432/?Action=connect&X-Amz-Signature=sig1"
    );
    let calls = home.calls();
    let asked = ["configure", "get", "sso_role_name", "--profile", "shop"];
    assert_eq!(calls.len(), 2, "{calls:?}");
    assert_eq!(calls[0], asked);
    assert_eq!(
        calls.last().unwrap(),
        &[
            "rds",
            "generate-db-auth-token",
            "--hostname",
            ADDRESS,
            "--port",
            "5433",
            "--username",
            user,
            "--region",
            "eu-west-1",
            "--profile",
            "shop",
        ]
    );
    assert!(!home.path("ran").exists());
    assert!(!home.read("args").contains("login"));
}

#[test]
fn the_token_is_in_no_argument_and_no_variable_of_anything_started_after() {
    let home = home();
    let first = ask().unwrap();
    ask().unwrap();
    assert!(!home.read("args").contains(&first));
    assert!(!home.read("env").contains(&first));
    assert!(std::env::vars_os().all(|(_, value)| value != first.as_str()));
}

/// Every way of signing in that is not SSO, beside a good `sso_session`: `aws` would use it.
#[test]
fn a_profile_with_another_way_to_sign_in_is_refused() {
    let home = home();
    for key in [
        "role_arn",
        "web_identity_token_file",
        "credential_process",
        "aws_access_key_id",
        "aws_secret_access_key",
        "aws_session_token",
    ] {
        home.profile(&format!("sso_session = work\n{key} = x\n"));
        assert_eq!(ask(), Err(AwsFailed::NotSso), "{key}");
    }
    assert!(home.calls().is_empty(), "{:?}", home.calls());
}

#[test]
fn a_profile_that_is_not_whole_sso_is_refused() {
    let home = home();
    for text in [
        "",
        "[profile other]\nsso_session = work\n",
        "[profile shop]\naws_access_key_id = x\n",
        "[profile shop]\nsso_session = work\nsso_role_name = Reader\n",
        "[profile shop]\nsso_account_id = 1\nsso_role_name = Reader\n",
    ] {
        std::fs::write(home.path(".aws/config"), text).unwrap();
        assert_eq!(ask(), Err(AwsFailed::NotSso), "{text}");
    }
    home.profile("sso_session = work\n");
    std::fs::remove_file(home.path("role")).unwrap();
    assert_eq!(ask(), Err(AwsFailed::NotSso), "no sso_role_name");
    std::fs::remove_file(home.path(".aws/config")).unwrap();
    assert_eq!(ask(), Err(AwsFailed::NotSso), "no file");
    assert!(!home.read("args").contains("generate-db-auth-token"));
}

#[test]
fn the_older_way_of_writing_an_sso_profile_passes() {
    let home = home();
    home.profile("sso_start_url = https://example.awsapps.com/start\n");
    assert!(ask().is_ok());
}

/// Core reads the file that `AWS_CONFIG_FILE` names, so `yard` does; its rules are the same.
#[test]
fn the_configuration_file_that_the_environment_names_is_judged_alike() {
    let home = home();
    std::fs::write(home.path("moved"), section("sso_session = work\n")).unwrap();
    std::fs::remove_file(home.path(".aws/config")).unwrap();
    std::env::set_var("AWS_CONFIG_FILE", "~/moved");
    let asked = ask();
    std::fs::write(
        home.path("moved"),
        section("sso_session = work\nrole_arn = x\n"),
    )
    .unwrap();
    let refused = ask();
    std::env::remove_var("AWS_CONFIG_FILE");
    assert!(asked.is_ok(), "{asked:?}");
    assert_eq!(refused, Err(AwsFailed::NotSso));
}

#[test]
fn a_configuration_that_cannot_be_read_gives_no_token() {
    let home = home();
    std::fs::write(home.path("broken-config"), "").unwrap();
    assert_eq!(ask(), Err(AwsFailed::Failed));
    std::fs::remove_file(home.path(".aws/config")).unwrap();
    std::fs::create_dir(home.path(".aws/config")).unwrap();
    assert_eq!(ask(), Err(AwsFailed::Failed));
    assert!(!home.read("args").contains("generate-db-auth-token"));
}

#[test]
fn variables_that_would_redirect_or_replace_the_login_do_not_reach_aws() {
    let home = home();
    let set = [
        "AWS_ENDPOINT_URL",
        "AWS_ENDPOINT_URL_SSO",
        "AWS_ACCESS_KEY_ID",
        "AWS_SECRET_ACCESS_KEY",
        "AWS_SESSION_TOKEN",
        "AWS_PROFILE",
        "AWS_ROLE_ARN",
        "AWS_WEB_IDENTITY_TOKEN_FILE",
        "AWS_CONTAINER_CREDENTIALS_FULL_URI",
    ];
    for name in set {
        std::env::set_var(name, "from-the-agent");
    }
    std::env::set_var("AWS_SHARED_CREDENTIALS_FILE", "from-the-agent");
    let asked = ask();
    for name in set {
        std::env::remove_var(name);
    }
    std::env::remove_var("AWS_SHARED_CREDENTIALS_FILE");
    assert!(asked.is_ok(), "{asked:?}");
    let seen = home.read("env");
    assert!(!seen.contains("from-the-agent"), "{seen}");
    for line in [
        "AWS_SHARED_CREDENTIALS_FILE=/dev/null",
        "AWS_IGNORE_CONFIGURED_ENDPOINT_URLS=true",
        "AWS_EC2_METADATA_DISABLED=true",
        "AWS_CLI_AUTO_PROMPT=off",
        "BROWSER=/usr/bin/false",
    ] {
        assert!(seen.lines().any(|l| l == line), "{line}");
    }
}

#[test]
fn an_expired_login_is_told_apart_from_a_failure() {
    let home = home();
    for (how, failed) in [
        ("expired", AwsFailed::Expired),
        ("fail", AwsFailed::Failed),
        ("nothing", AwsFailed::Failed),
        ("huge", AwsFailed::Failed),
        ("two-lines", AwsFailed::Failed),
    ] {
        home.behaves(how);
        assert_eq!(ask(), Err(failed), "{how}");
    }
}

#[test]
fn no_aws_program_is_said() {
    let home = home();
    std::env::set_var("SWITCHYARD_AWS", home.path("no-such-aws"));
    assert_eq!(ask(), Err(AwsFailed::NoProgram));
    let path = std::env::var_os("PATH");
    std::env::remove_var("SWITCHYARD_AWS");
    std::env::set_var("PATH", home.path("empty"));
    let asked = ask();
    if let Some(path) = path {
        std::env::set_var("PATH", path);
    }
    assert_eq!(asked, Err(AwsFailed::NoProgram));
}

#[test]
fn a_slow_aws_is_ended() {
    let home = home();
    home.behaves("slow");
    let started = Instant::now();
    let asked = token_within(&login(), ADDRESS, 5432, "agent_ro", Duration::from_secs(2));
    assert_eq!(asked.err(), Some(AwsFailed::Failed));
    assert!(started.elapsed() < Duration::from_secs(20));
    // The stand-in and what it started are gone; the latter is reaped by whoever adopted it.
    let running: Vec<i32> = home
        .read("running")
        .split_whitespace()
        .map(|pid| pid.parse().unwrap())
        .collect();
    assert_eq!(running.len(), 2);
    // SAFETY: signal 0 sends nothing and says whether the process is there.
    let there = |pid: &i32| unsafe { libc::kill(*pid, 0) } == 0;
    while running.iter().any(there) && started.elapsed() < Duration::from_secs(15) {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(!running.iter().any(there), "{running:?}");
}
