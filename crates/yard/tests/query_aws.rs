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
    std::fs::create_dir(dir.path().join("profile")).unwrap();
    let home = Home { dir, _held: held };
    home.profile("sso_session", "work");
    home
}

impl Home {
    fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }
    fn profile(&self, key: &str, value: &str) {
        std::fs::write(self.path("profile").join(key), value).unwrap();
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
    for key in ["role_arn", "credential_process", "sso_session"] {
        let asked = ["configure", "get", key, "--profile", "shop"];
        assert!(calls.iter().any(|c| *c == asked), "{key}: {calls:?}");
    }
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

#[test]
fn a_profile_that_assumes_a_role_or_runs_a_process_is_refused() {
    for (key, value) in [
        ("role_arn", "arn:aws:iam::1:role/x"),
        ("credential_process", "/bin/true"),
    ] {
        let home = home();
        home.profile(key, value);
        assert_eq!(ask(), Err(AwsFailed::NotSso), "{key}");
        assert!(!home.read("args").contains("generate-db-auth-token"));
    }
}

#[test]
fn a_profile_with_keys_and_no_sso_is_refused() {
    let home = home();
    std::fs::remove_file(home.path("profile/sso_session")).unwrap();
    home.profile("aws_access_key_id", "AKIAEXAMPLE");
    assert_eq!(ask(), Err(AwsFailed::NotSso));
    assert!(!home.read("args").contains("aws_access_key_id"));
    assert!(!home.read("args").contains("generate-db-auth-token"));
    // The older way of writing an SSO profile.
    home.profile("sso_start_url", "https://example.awsapps.com/start");
    assert!(ask().is_ok());
}

#[test]
fn a_profile_that_cannot_be_read_gives_no_token() {
    let home = home();
    home.profile("broken", "");
    std::fs::write(home.path("broken-config"), "").unwrap();
    assert_eq!(ask(), Err(AwsFailed::Failed));
    assert!(!home.read("args").contains("generate-db-auth-token"));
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
}
