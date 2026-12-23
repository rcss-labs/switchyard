//! Opt-in macOS test with the real `security` tool, using ONLY a temporary keychain file. Ignored by
//! default; run it with `-- --ignored` after the owner agrees, or in a throwaway virtual Mac.
#![cfg(target_os = "macos")]

use std::process::Command;
use std::sync::Arc;
use switchyard_secrets::{KeychainBackend, Secret, SystemKeychain, SystemRunner};

fn security(args: &[&str]) {
    let status = Command::new("/usr/bin/security").args(args).status();
    assert!(status.unwrap().success(), "security {}", args[0]);
}

#[test]
#[ignore = "touches a real (temporary) keychain; run only with the owner's approval"]
fn temporary_keychain_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("switchyard-test.keychain-db");
    let path = path.to_str().unwrap();
    security(&["create-keychain", "-p", "throwaway-password", path]);
    security(&["unlock-keychain", "-p", "throwaway-password", path]);

    let store = SystemKeychain::new(Arc::new(SystemRunner)).at_path(path);
    let read = |account: &str| {
        let value = store.get("switchyard-test", account).unwrap();
        value.map(|v| v.expose().to_string())
    };
    assert_eq!(read("missing"), None);
    assert!(!store.exists("switchyard-test", "missing").unwrap());
    let account = "an \"odd\" na\\me \u{e4}";
    let long = "\u{e4}\u{2713}k\n".repeat(2000);
    let values = [
        "plain",
        "",
        "0x4142",
        "a\\b\"c",
        "p\u{e4}ss w\u{f6}rd \u{2713}\nline2\n",
        &long,
        "short",
    ];
    for value in values {
        let secret = Secret::new(value.into());
        store.set("switchyard-test", account, &secret).unwrap();
        assert_eq!(read(account).as_deref(), Some(value));
        assert!(store.exists("switchyard-test", account).unwrap());
    }

    // An entry without our kind is saved again, and the value stays.
    let old = ["add-generic-password", "-s", "switchyard-test", "-a", "old"];
    security(&[&old[..], &["-w", "made-up", path]].concat());
    assert_eq!(read("old").as_deref(), Some("made-up"));
    let find = [
        "find-generic-password",
        "-s",
        "switchyard-test",
        "-a",
        "old",
        path,
    ];
    let shown = Command::new("/usr/bin/security").args(find).output();
    let shown = String::from_utf8(shown.unwrap().stdout).unwrap();
    assert!(
        shown.contains("\"desc\"<blob>=\"Switchyard secret\""),
        "{shown}"
    );
    assert_eq!(read("old").as_deref(), Some("made-up"));
    security(&["delete-keychain", path]);
}
