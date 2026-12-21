//! Opt-in macOS test using ONLY a temporary keychain file in a temp dir. It is not added
//! to the search list and the default keychain is not changed. Ignored by default; run
//! with `cargo test -p switchyard-secrets --test real_macos_keychain -- --ignored`
//! only after the owner agrees.
#![cfg(target_os = "macos")]

use security_framework::os::macos::keychain::CreateOptions;
use switchyard_secrets::{KeychainBackend, Secret, SystemKeychain};

#[test]
#[ignore = "touches a real (temporary) keychain; run only with the owner's approval"]
fn temporary_keychain_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("switchyard-test.keychain-db");
    let keychain = CreateOptions::new()
        .password("throwaway-password")
        .create(&path)
        .unwrap();

    let store = SystemKeychain::at_path(&path);
    assert!(store.get("switchyard-test", "missing").unwrap().is_none());
    let value = "p\u{e4}ss w\u{f6}rd \u{2713}\nline2";
    store
        .set("switchyard-test", "item", &Secret::new(value.into()))
        .unwrap();
    assert_eq!(
        store
            .get("switchyard-test", "item")
            .unwrap()
            .unwrap()
            .expose(),
        value
    );
    store
        .set("switchyard-test", "item", &Secret::new("second".into()))
        .unwrap();
    assert_eq!(
        store
            .get("switchyard-test", "item")
            .unwrap()
            .unwrap()
            .expose(),
        "second"
    );
    // Dropping the handle and the temp dir removes the keychain file.
    drop(keychain);
}
