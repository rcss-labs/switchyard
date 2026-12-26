use super::*;
use chrono::{FixedOffset, TimeZone, Utc};
use switchyard_proto::AwsProfiles;

fn fixture() -> AwsProfiles {
    let text = include_str!("../../../../../crates/proto/tests/fixtures/aws_profiles.json");
    serde_json::from_str(text).unwrap()
}

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}

#[test]
fn a_change_keeps_what_was_not_changed_and_what_is_not_known() {
    let stored = json!({"tag_key": "team", "newer_field": 7,
        "profiles": [{"name": "sandbox", "on": false, "note": "kept"}]});
    let saved = apply(
        Some(&stored),
        &AwsChange::Profile {
            name: "staging".into(),
            on: false,
        },
    );
    assert_eq!(saved["tag_key"], "team");
    assert_eq!(saved["newer_field"], 7);
    assert_eq!(saved["cost_min_usd"], 5.0);
    assert_eq!(
        saved["profiles"],
        json!([{"name": "sandbox", "on": false, "note": "kept"}, {"name": "staging", "on": false}])
    );
    let again = apply(Some(&saved), &AwsChange::CostMin(2.5));
    assert_eq!(again["cost_min_usd"], 2.5);
    assert_eq!(again["profiles"], saved["profiles"]);
}

fn choice(name: &str, on: bool) -> AwsChange {
    AwsChange::Profile {
        name: name.into(),
        on,
    }
}

fn stored() -> AwsSettings {
    AwsSettings::default()
}

#[test]
fn switching_on_the_second_profile_of_an_account_swaps_them() {
    let profiles = fixture().profiles;
    let mut draft = AwsDraft::default();
    draft.switch(&profiles, &[], "production-admin", true);
    assert!(draft.on(&profiles[2]) && !draft.on(&profiles[0]));
    assert_eq!(
        draft.changes(&stored(), '.').unwrap(),
        [
            choice("production-admin", true),
            choice("production", false)
        ]
    );
    // And back again: nothing is left to save.
    draft.switch(&profiles, &[], "production", true);
    assert!(draft.is_empty(), "{draft:?}");
}

#[test]
fn a_switch_shows_cores_answer_until_the_owner_changes_it() {
    let mut profiles = fixture().profiles;
    let mut draft = AwsDraft::default();
    draft.switch(&profiles, &[], "staging", false);
    profiles[0].on = false;
    assert!(!draft.on(&profiles[0]), "Core's answer");
    assert!(!draft.on(&profiles[1]), "the owner's");
    let sent = draft.clone();
    draft.tag_key = Some("team".into());
    draft.saved(&sent);
    assert!(!draft.on(&profiles[1]), "kept until Core has answered");
    draft.answered();
    assert!(draft.on(&profiles[1]), "Core's answer counts again");
    assert_eq!(draft.tag_key.as_deref(), Some("team"), "written meanwhile");
}

#[test]
fn only_what_differs_is_saved_and_a_bad_amount_saves_nothing() {
    let mut draft = AwsDraft {
        tag_key: Some(" team ".into()),
        alarms: Some(true),
        costs: Some(false),
        regions: Some("eu-west-1, us-east-1".into()),
        amount: Some("5".into()),
        ..AwsDraft::default()
    };
    assert_eq!(
        draft.changes(&stored(), '.').unwrap(),
        [
            AwsChange::Regions(names(&["eu-west-1", "us-east-1"])),
            AwsChange::TagKey("team".into()),
            AwsChange::Costs(false),
        ]
    );
    draft.amount = Some("1,000".into());
    assert_eq!(draft.changes(&stored(), ','), Err(AMOUNT_PROBLEM));
}

#[test]
fn a_profile_shows_its_account_its_twin_and_its_problem() {
    let profiles = fixture().profiles;
    assert_eq!(profile_lines(&profiles[0]), "1111\u{2026}1111");
    assert_eq!(profile_lines(&profiles[1]), "2222\u{2026}2222");
    assert_eq!(
        profile_lines(&profiles[2]),
        "1111\u{2026}1111 \u{b7} Same account as production"
    );
}

#[test]
fn cost_profiles_are_all_until_one_is_taken_out() {
    let on = names(&["production", "staging"]);
    assert_eq!(
        cost_rows(&[], &on),
        [
            ("production".to_string(), true, true),
            ("staging".to_string(), true, true)
        ]
    );
    let one = tick_cost(&[], &on, "staging", false);
    assert_eq!(one, names(&["production"]));
    // The last one cannot be taken out.
    assert_eq!(cost_rows(&one, &on)[0], ("production".into(), true, false));
    assert_eq!(tick_cost(&one, &on, "staging", true), Vec::<String>::new());
    // A profile that is off stays chosen.
    let kept = names(&["production", "sandbox"]);
    assert_eq!(
        tick_cost(&kept, &on, "staging", true),
        names(&["production", "sandbox", "staging"])
    );
}

#[test]
fn the_amount_is_read_and_shown_as_the_locale_writes_it() {
    for (text, sign, amount) in [
        ("0", '.', Some(0.0)),
        ("2.5", '.', Some(2.5)),
        ("2.50", '.', Some(2.5)),
        ("1000", '.', Some(1000.0)),
        (" 2.5 ", ',', Some(2.5)),
        ("2,5", ',', Some(2.5)),
        ("2,5", '.', None),
        // Two readings: a thousand, or one.
        ("1.000", '.', None),
        ("1,000", '.', None),
        ("1.000", ',', None),
        ("1,000", ',', None),
        ("1,000.5", ',', None),
        ("-1", '.', None),
        ("five", '.', None),
        ("1e3", '.', None),
        ("inf", '.', None),
        ("", '.', None),
        (".", '.', None),
    ] {
        assert_eq!(parse_amount(text, sign), amount, "{text:?} {sign}");
    }
    assert_eq!(amount_text(5.0, ','), "5");
    assert_eq!(amount_text(2.5, ','), "2,5");
    assert_eq!(amount_text(2.5, '.'), "2.5");
}

#[test]
fn regions_are_read_from_a_list() {
    assert_eq!(
        regions_from("eu-west-1, us-east-1  eu-west-1,"),
        names(&["eu-west-1", "us-east-1"])
    );
    assert!(regions_from("  ").is_empty());
}

#[test]
fn alarms_need_a_tag_and_say_how_often_they_are_checked() {
    assert_eq!(
        alarm_line("", Some(120)).as_deref(),
        Some("Set a tag to see alarms. Checked about every 2 minutes")
    );
    assert_eq!(alarm_line("", None).as_deref(), Some(NO_TAG));
    assert_eq!(
        alarm_line("switchyard", Some(120)).as_deref(),
        Some("Checked about every 2 minutes")
    );
    assert_eq!(
        alarm_line("switchyard", Some(150)).as_deref(),
        Some("Checked about every 3 minutes")
    );
    assert_eq!(alarm_line("switchyard", None), None);
}

#[test]
fn the_cost_line_takes_both_values_from_core() {
    let zone = FixedOffset::east_opt(3600).unwrap();
    let now = zone.with_ymd_and_hms(2026, 12, 25, 14, 0, 0).unwrap();
    let at = |d, h| Some(Utc.with_ymd_and_hms(2026, 12, d, h, 10, 0).unwrap());
    assert_eq!(
        cost_line(0.6, at(26, 8), &now),
        "Once a day: about $0.60 a month. Next: tomorrow, 09:10"
    );
    assert_eq!(
        cost_line(1.2, at(25, 15), &now),
        "Once a day: about $1.20 a month. Next: today, 16:10"
    );
    assert_eq!(
        cost_line(0.3, at(28, 8), &now),
        "Once a day: about $0.30 a month. Next: 28 Dec, 09:10"
    );
    assert_eq!(
        cost_line(0.6, None, &now),
        "Once a day: about $0.60 a month."
    );
}

#[test]
fn each_expired_login_has_one_command() {
    let mut profiles = fixture().profiles;
    let mut entry = ConnectorStatus {
        name: "aws".into(),
        is_set: true,
        ..ConnectorStatus::default()
    };
    let staging = "aws sso login --profile staging".to_string();
    assert_eq!(
        login_commands(Some(&entry), &profiles),
        std::slice::from_ref(&staging)
    );
    // A second profile of the same login, and a second login.
    profiles[0].command = Some(staging.clone());
    profiles[3].on = true;
    profiles[3].command = Some("aws sso login --profile sandbox".into());
    assert_eq!(
        login_commands(Some(&entry), &profiles),
        [staging.clone(), "aws sso login --profile sandbox".into()]
    );
    entry.command = Some(staging.clone());
    assert_eq!(
        login_commands(Some(&entry), &[]),
        std::slice::from_ref(&staging)
    );
    entry.is_set = false;
    assert!(login_commands(Some(&entry), &profiles).is_empty());
    // The card says them also before AWS is connected, each once.
    assert_eq!(commands(Some(&entry), &profiles).len(), 2);
    assert!(login_commands(None, &profiles).is_empty());
    assert_eq!(
        login_line(&staging),
        "Your AWS login has expired. Run aws sso login --profile staging"
    );
}

#[test]
fn the_empty_inbox_names_aws_where_it_names_the_other_sources() {
    for yumdrake in [false, true] {
        let (none, empty) = empty_words(yumdrake, true);
        assert!(none.contains(" or AWS"), "{none}");
        assert!(empty.contains("AWS alarms and unusual costs"), "{empty}");
        let (none, empty) = empty_words(yumdrake, false);
        assert!(!none.contains("AWS") && !empty.contains("AWS"));
    }
}

#[test]
fn a_swap_takes_the_old_name_out_of_the_cost_profiles() {
    let profiles = fixture().profiles;
    let chosen = names(&["production", "staging"]);
    let mut draft = AwsDraft::default();
    draft.switch(&profiles, &chosen, "production-admin", true);
    assert_eq!(
        draft.cost_profiles,
        Some(names(&["production-admin", "staging"]))
    );
    draft.switch(&profiles, &chosen, "production", true);
    assert!(draft.is_empty(), "{draft:?}");
    // All that are on stays all that are on.
    draft.switch(&profiles, &[], "production-admin", true);
    assert_eq!(draft.cost_profiles, None);
}

#[test]
fn chosen_profiles_that_are_all_off_are_said() {
    let on = names(&["production"]);
    assert!(none_on(&names(&["sandbox"]), &on));
    assert!(!none_on(&[], &on), "all that are on");
    assert!(!none_on(&names(&["sandbox", "production"]), &on));
}

#[test]
fn a_command_in_a_sentence_is_shown_as_one() {
    let (text, spans) = code_spans(NO_PROFILE);
    assert_eq!(text, "No SSO profile found. Run aws configure sso.");
    assert_eq!(&text[spans[0].clone()], "aws configure sso");
    assert_eq!(code_spans("a ` b"), ("a ` b".into(), vec![]));
}

#[test]
fn what_is_reversed_while_a_save_runs_is_not_lost() {
    let profiles = fixture().profiles;
    let old = AwsSettings {
        cost_profiles: names(&["production"]),
        ..AwsSettings::default()
    };
    let mut draft = AwsDraft::default();
    draft.switch(&profiles, &old.cost_profiles, "staging", false);
    draft.alarms = Some(false);
    draft.tag_key = Some("team".into());
    draft.cost_profiles = Some(names(&["production", "staging"]));
    let sent = draft.send();
    // All of it back, while Core has not answered.
    draft.switch(&profiles, &old.cost_profiles, "staging", true);
    draft.alarms = Some(true);
    draft.tag_key = Some(String::new());
    draft.cost_profiles = Some(old.cost_profiles.clone());
    draft.prune(&old, "", '.');
    draft.saved(&sent);
    assert!(draft.on(&profiles[1]), "staging is on again");
    let new = AwsSettings {
        alarms: false,
        tag_key: "team".into(),
        cost_profiles: names(&["production", "staging"]),
        ..AwsSettings::default()
    };
    let changes = draft.changes(&new, '.').unwrap();
    for change in [
        AwsChange::Profile {
            name: "staging".into(),
            on: true,
        },
        AwsChange::Alarms(true),
        AwsChange::TagKey(String::new()),
        AwsChange::CostProfiles(names(&["production"])),
    ] {
        assert!(changes.contains(&change), "{change:?}: {changes:?}");
    }
}

#[test]
fn a_save_that_failed_lets_what_is_reversed_go() {
    let old = AwsSettings::default();
    let mut draft = AwsDraft {
        alarms: Some(false),
        ..AwsDraft::default()
    };
    draft.send();
    draft.failed(&fixture().profiles);
    draft.alarms = Some(true);
    draft.prune(&old, "", '.');
    assert!(draft.is_empty(), "{draft:?}");
}

#[test]
fn a_save_without_changes_leaves_a_running_save_protected() {
    let mut draft = AwsDraft {
        alarms: Some(false),
        ..AwsDraft::default()
    };
    draft.send();
    let again = draft.clone();
    draft.nothing_to_send(&again);
    assert_eq!(draft.sending, 1);
    assert_eq!(draft.alarms, Some(false), "not yet known to be stored");
}

#[test]
fn after_a_failed_save_a_reversed_switch_does_not_stay() {
    let profiles = fixture().profiles;
    let mut draft = AwsDraft::default();
    draft.switch(&profiles, &[], "staging", false);
    draft.switch(&profiles, &[], "sandbox", true);
    draft.send();
    draft.switch(&profiles, &[], "staging", true);
    draft.failed(&profiles);
    assert_eq!(
        draft.profiles,
        [("sandbox".to_string(), true)],
        "only what still differs"
    );
}
