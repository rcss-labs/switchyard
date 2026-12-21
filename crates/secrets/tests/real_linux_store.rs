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
