//! The fixtures that the apps run their fake Core with are exactly what these types say.

use serde::{de::DeserializeOwned, Serialize};
use serde_json::{json, Value};
use switchyard_proto::*;

fn same<T: DeserializeOwned + Serialize>(text: &str) -> T {
    let written: Value = serde_json::from_str(text).unwrap();
    let typed: T = serde_json::from_value(written.clone()).unwrap();
    assert_eq!(serde_json::to_value(&typed).unwrap(), written);
    typed
}

macro_rules! fixture {
    ($name:literal) => {
        include_str!(concat!("../../core/tests/fixtures/", $name))
    };
}

#[test]
fn the_fixtures_are_what_the_types_say() {
    same::<Branches>(fixture!("branches.json"));
    same::<SeenFiles>(fixture!("files_seen.json"));
    same::<Toolbox>(fixture!("toolbox.json"));
    same::<Running>(fixture!("running.json"));
    let bundles = same::<Vec<Bundle>>(fixture!("bundles.json"));
    assert!(bundles.iter().any(|b| b.state == BundleState::GivenAsIs));
    same::<Account>(fixture!("account.json"));
}

#[test]
fn old_stored_settings_load_with_the_aws_question_on() {
    let old: Settings = serde_json::from_value(json!({"poll_interval_seconds": 60})).unwrap();
    assert!(old.ask_aws_identity);
    assert!(old.toolbox_names.is_empty() && old.account_marks.is_empty());
}
