//! What the rounds say through `connect`, on a connected Core that asks nothing.

use super::*;
use crate::bus::EventBus;
use crate::config::CoreConfig;
use std::sync::Arc;
use switchyard_secrets::{CommandOutput, CommandRunner, CommandSpec};
use switchyard_store::Store;
use tokio::sync::mpsc;

struct NoCommands;
impl CommandRunner for NoCommands {
    fn run(&self, _: &CommandSpec) -> std::io::Result<CommandOutput> {
        Err(std::io::ErrorKind::Unsupported.into())
    }
}

const SILENT_ROUND: &str = "AWS cannot be reached: nobody answered.";

struct Rig {
    _dir: tempfile::TempDir,
    engine: Arc<Engine>,
    events: mpsc::Receiver<Arc<str>>,
}

/// Connected, with one profile of one login.
fn rig(kept: serde_json::Value) -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = CoreConfig::from_env().unwrap();
    cfg.home = dir.path().into();
    cfg.data_dir = dir.path().into();
    cfg.aws_config_file = dir.path().join("config");
    std::fs::write(
        &cfg.aws_config_file,
        "[profile one]\nsso_session = work\nsso_account_id = 111111111111\n",
    )
    .unwrap();
    std::fs::write(dir.path().join("aws.json"), kept.to_string()).unwrap();
    let http = switchyard_intake::FakeHttp::new(|_| {
        switchyard_intake::HttpResponse::json(200, &json!({}))
    });
    let bus = EventBus::new();
    let (tx, events) = mpsc::channel(100);
    bus.subscribe(1, tx, Arc::new(tokio::sync::watch::channel(false).0));
    let engine = Engine::new(
        cfg,
        Arc::new(Store::open(dir.path().join("db")).unwrap()),
        Arc::new(Broker::new(Arc::new(NoCommands))),
        Arc::new(http),
        bus,
    );
    Rig {
        _dir: dir,
        engine,
        events,
    }
}

fn connected() -> Rig {
    rig(json!({"connected": true, "worked_at": "2026-12-25T09:00:00Z"}))
}

fn work() -> SsoLogin {
    SsoLogin::Session("work".into())
}

impl Rig {
    fn state(&self) -> ConnectorState {
        self.engine.aws_entry().state
    }

    fn problem(&self) -> Option<String> {
        self.engine.aws_profiles().profiles[0].problem.clone()
    }

    fn notices(&mut self) -> usize {
        std::iter::from_fn(|| self.events.try_recv().ok())
            .filter(|line| line.contains("connector_refused"))
            .count()
    }

    fn silent(&self, rounds: usize) {
        for _ in 0..rounds {
            self.engine.aws_unreachable(SILENT_ROUND);
        }
    }
}

#[tokio::test]
async fn the_entry_is_unreachable_at_the_third_silent_round_in_a_row() {
    let rig = connected();
    rig.silent(2);
    assert_eq!(rig.state(), ConnectorState::Connected);
    rig.silent(1);
    assert_eq!(rig.state(), ConnectorState::Unreachable);
    assert_eq!(
        rig.engine.aws_entry().problem.as_deref(),
        Some(SILENT_ROUND)
    );
}

#[tokio::test]
async fn a_refused_state_is_not_hidden_by_silence() {
    let rig = connected();
    rig.engine.aws_login_expired(&work(), "one");
    rig.silent(3);
    assert_eq!(rig.state(), ConnectorState::Refused);
    assert_eq!(rig.engine.aws_entry().problem.as_deref(), Some(EXPIRED));
}

#[tokio::test]
async fn a_login_that_works_ends_unreachable_expiry_and_the_count() {
    let mut rig = connected();
    rig.silent(2);
    rig.engine.aws_login_works(&work());
    rig.silent(2);
    assert_eq!(rig.state(), ConnectorState::Connected);
    rig.silent(1);
    rig.engine.aws_login_works(&work());
    assert_eq!(rig.state(), ConnectorState::Connected);

    rig.engine.aws_login_expired(&work(), "one");
    rig.engine.aws_login_expired(&work(), "one");
    assert_eq!(rig.notices(), 1);
    rig.engine.aws_login_works(&work());
    assert_eq!(rig.problem(), None);
    rig.engine.aws_login_expired(&work(), "one");
    assert_eq!(rig.notices(), 1);
}

#[tokio::test]
async fn an_expired_login_ends_unreachable_and_the_count() {
    let rig = connected();
    rig.silent(3);
    rig.engine.aws_login_expired(&work(), "one");
    assert_eq!(rig.state(), ConnectorState::Refused);
    rig.engine.aws_login_works(&work());
    rig.silent(2);
    rig.engine.aws_login_expired(&work(), "one");
    rig.engine.aws_login_works(&work());
    rig.silent(2);
    assert_eq!(rig.state(), ConnectorState::Connected);
}

#[tokio::test]
async fn a_profile_problem_is_an_answer_of_aws() {
    let rig = connected();
    for problem in [Some("No alarms for you."), None] {
        rig.silent(3);
        assert_eq!(rig.state(), ConnectorState::Unreachable);
        rig.engine
            .aws_profile_problem("one", problem.map(str::to_string));
        assert_eq!(rig.state(), ConnectorState::Connected);
        assert_eq!(rig.problem().as_deref(), problem);
        rig.silent(2);
        assert_eq!(rig.state(), ConnectorState::Connected);
        rig.engine.aws_login_works(&work());
    }
}

#[tokio::test]
async fn the_identity_problem_comes_first_and_none_lifts_it() {
    let rig = rig(json!({"connected": true, "identity": {"one": "Refused by SSO."}}));
    assert_eq!(rig.state(), ConnectorState::Refused);
    rig.engine
        .aws_profile_problem("one", Some("No alarms for you.".into()));
    assert_eq!(rig.problem().as_deref(), Some("Refused by SSO."));
    assert_eq!(rig.state(), ConnectorState::Refused);
    rig.engine.aws_profile_problem("one", None);
    assert_eq!(rig.problem(), None);
    assert_ne!(rig.state(), ConnectorState::Refused);
}
