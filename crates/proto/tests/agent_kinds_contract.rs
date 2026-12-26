//! The wire shapes of "Agent kinds" and "OpenCode" in docs/api.md.

use serde_json::{json, Value};
use std::collections::BTreeMap;
use switchyard_proto::kinds::{self, AgentKinds, KindOnWire};
use switchyard_proto::{
    CliCheck, Host, HostStatus, Launch, LaunchHelper, LaunchKind, Settings, StopPlan,
};

const FIXTURE: &str = include_str!("fixtures/agent_kinds.json");

#[test]
fn the_kinds_answer_reads_as_the_fixture() {
    let fixture: Value = serde_json::from_str(FIXTURE).unwrap();
    let answer = AgentKinds {
        kinds: kinds::TABLE.iter().map(KindOnWire::from).collect(),
    };
    assert_eq!(serde_json::to_value(&answer).unwrap(), fixture);
    let read: AgentKinds = serde_json::from_value(fixture).unwrap();
    assert_eq!(read, answer);
}

#[test]
fn a_kind_without_asks_less_leaves_it_out() {
    let fixture: Value = serde_json::from_str(FIXTURE).unwrap();
    for (row, asks_less) in [(0, false), (1, false), (2, true)] {
        let read: KindOnWire = serde_json::from_value(fixture["kinds"][row].clone()).unwrap();
        assert_eq!(read.asks_less.is_some(), asks_less);
        let written = serde_json::to_value(&read).unwrap();
        assert_eq!(written.get("asks_less").is_some(), asks_less);
    }
}

#[test]
fn an_ability_of_a_newer_version_is_kept() {
    let mut newer: Value = serde_json::from_str(FIXTURE).unwrap();
    newer["kinds"][0]["wire"] = json!("another");
    newer["kinds"][0]["abilities"]["answers"] = json!("telepathy");
    newer["kinds"][0]["abilities"]["flies"] = json!(true);
    let read: AgentKinds = serde_json::from_value(newer.clone()).unwrap();
    assert_eq!(serde_json::to_value(&read).unwrap(), newer);
}

fn launch() -> Launch {
    Launch {
        run_id: "r".into(),
        generation: 1,
        kind: LaunchKind::Local,
        argv: vec!["claude".into()],
        env: BTreeMap::new(),
        cwd: "/w".into(),
        stop: StopPlan::default(),
        helper: None,
    }
}

#[test]
fn a_launch_without_a_helper_is_written_as_before() {
    assert_eq!(
        serde_json::to_string(&launch()).unwrap(),
        r#"{"run_id":"r","generation":1,"kind":"local","argv":["claude"],"env":{},"cwd":"/w","stop":{"term_wait_ms":5000,"kill_wait_ms":2000}}"#
    );
    let read: Launch = serde_json::from_str(&serde_json::to_string(&launch()).unwrap()).unwrap();
    assert_eq!(read, launch());
}

#[test]
fn a_helper_shows_no_argument_in_debug() {
    let helper = LaunchHelper {
        kind: switchyard_proto::HELPER_OPENCODE_SERVER.into(),
        argv: vec!["/bin/opencode".into(), "private-argument".into()],
        first_message: None,
        next_message: None,
    };
    let with = Launch {
        helper: Some(helper.clone()),
        ..launch()
    };
    for shown in [format!("{helper:?}"), format!("{with:?}")] {
        assert!(shown.contains("/bin/opencode"), "{shown}");
        assert!(!shown.contains("private-argument"), "{shown}");
    }
    let read: Launch = serde_json::from_str(&serde_json::to_string(&with).unwrap()).unwrap();
    assert_eq!(read, with);
}

#[test]
fn old_settings_and_hosts_read_with_an_empty_opencode_path() {
    let settings: Settings = serde_json::from_value(json!({})).unwrap();
    assert_eq!(settings.opencode_path, "");
    let written = serde_json::to_value(&settings).unwrap();
    assert!(written.get("opencode_path").is_none());

    let old = json!({"name": "dev", "ssh_target": "me@dev", "status": "connected"});
    let host: Host = serde_json::from_value(old).unwrap();
    assert_eq!(host.opencode_path, None);
    assert_eq!(host.status, HostStatus::Connected);
    let written = serde_json::to_value(&host).unwrap();
    assert!(written.get("opencode_path").is_none());
}

#[test]
fn a_cli_check_without_the_new_fields_reads() {
    let old = json!({"agent": "claude", "found": true});
    let check: CliCheck = serde_json::from_value(old).unwrap();
    assert_eq!(check.providers, None);
    assert_eq!(check.too_old, None);
    let written = serde_json::to_value(&check).unwrap();
    assert!(written.get("providers").is_none());
    assert!(written.get("too_old").is_none());
}

#[test]
fn the_answer_to_an_agent_answered_by_api_and_the_usage_totals_read() {
    use switchyard_proto::{HookReply, PermissionReply, UsageTotals};
    let reply = HookReply {
        reply: PermissionReply::Reject,
    };
    assert_eq!(
        serde_json::to_value(reply).unwrap(),
        json!({"reply": "reject"})
    );
    assert_eq!(
        serde_json::to_value(PermissionReply::Once).unwrap(),
        json!("once")
    );
    let wire = json!({
        "conversation_id": "ses_1", "model": "anthropic/x", "input_tokens": 1,
        "output_tokens": 2, "cache_read_tokens": 3, "cache_write_tokens": 4
    });
    let totals: UsageTotals = serde_json::from_value(wire.clone()).unwrap();
    assert_eq!(totals.cost_usd, None);
    assert_eq!(serde_json::to_value(&totals).unwrap(), wire);
}

#[test]
fn opencode_is_a_word_on_the_wire() {
    let kind: switchyard_proto::AgentKind = serde_json::from_value(json!("opencode")).unwrap();
    assert_eq!(serde_json::to_value(kind).unwrap(), "opencode");
    assert_eq!(switchyard_proto::kinds::of(kind).name, "OpenCode");
}

#[test]
fn the_messages_are_written_only_when_there_are_any_and_never_shown() {
    let bare = json!({"kind": "opencode_server", "argv": ["opencode", "serve"]});
    let read: LaunchHelper = serde_json::from_value(bare.clone()).unwrap();
    assert_eq!(serde_json::to_value(&read).unwrap(), bare);

    let mut told = bare;
    told["first_message"] = json!("private words of the owner");
    told["next_message"] = json!("more private words");
    let helper: LaunchHelper = serde_json::from_value(told.clone()).unwrap();
    assert_eq!(serde_json::to_value(&helper).unwrap(), told);
    let with = Launch {
        helper: Some(helper.clone()),
        ..launch()
    };
    for shown in [
        format!("{helper:?} {helper:#?}"),
        format!("{with:?} {with:#?}"),
    ] {
        assert!(!shown.contains("private"), "{shown}");
    }
}
