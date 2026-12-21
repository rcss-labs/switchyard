//! Runs against a real Linux secret store. Ignored by default; driven by
//! `tests/docker/run.sh`, which provides an unlocked keyring inside a container.
//! `SWITCHYARD_REAL_STORE_TEST` selects `secret-service` or `kwallet`.

use std::sync::Arc;
use switchyard_proto::SourceKind;
use switchyard_secrets::{Broker, Platform, Secret, SecretsError, SystemRunner};

#[test]
#[ignore = "needs a real keyring; run via tests/docker/run.sh"]
fn real_store_round_trip_and_failure_modes() {
    let platform = match std::env::var("SWITCHYARD_REAL_STORE_TEST").as_deref() {
        Ok("secret-service") => Platform::SecretService,
        Ok("kwallet") => Platform::KWallet,
        other => panic!("set SWITCHYARD_REAL_STORE_TEST, got {other:?}"),
    };
    let broker = Broker::new(Arc::new(SystemRunner)).with_platform(platform);

    // Nothing stored yet: a clean "not found", not an error.
    assert!(broker.connector_token(SourceKind::Slack).unwrap().is_none());

    // Round trip, including non-ASCII and an inner newline.
    let value = "p\u{e4}ss w\u{f6}rd \u{2713}\nline2";
    broker
        .set_connector_token(SourceKind::Jira, Secret::new(value.into()))
        .unwrap();
    let back = broker.connector_token(SourceKind::Jira).unwrap().unwrap();
    assert_eq!(back.expose(), value);

    // Overwrite replaces.
    broker
        .set_connector_token(SourceKind::Jira, Secret::new("second".into()))
        .unwrap();
    assert_eq!(
        broker
            .connector_token(SourceKind::Jira)
            .unwrap()
            .unwrap()
            .expose(),
        "second"
    );

    // Unreachable store (no bus) must be an error, never "not found".
    // Runs last because it changes this process's environment.
    std::env::set_var("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nonexistent/bus");
    match broker.connector_token(SourceKind::Jira) {
        Err(SecretsError::StoreUnavailable { .. }) => {}
        other => panic!("expected StoreUnavailable, got {other:?}"),
    }
}

/// One scenario per container session; `SWITCHYARD_REAL_SCENARIO` selects the expectation.
#[test]
#[ignore = "needs a real keyring; run via tests/docker/run.sh"]
fn real_secret_service_scenario() {
    let broker = Broker::new(Arc::new(SystemRunner)).with_platform(Platform::SecretService);
    let result = broker.connector_token(SourceKind::Jira);
    match std::env::var("SWITCHYARD_REAL_SCENARIO").as_deref() {
        Ok("empty-unlocked") => assert!(result.unwrap().is_none()),
        Ok("locked") => match result {
            Err(SecretsError::StoreUnavailable { detail, .. }) => {
                assert!(detail.contains("locked"), "{detail}")
            }
            other => panic!("locked keyring must be unavailable, got {other:?}"),
        },
        Ok("missing-collection") => match result {
            Err(SecretsError::StoreUnavailable { detail, .. }) => {
                assert!(detail.contains("no default keyring"), "{detail}")
            }
            other => panic!("missing keyring must be unavailable, got {other:?}"),
        },
        other => panic!("unknown scenario {other:?}"),
    }
}
