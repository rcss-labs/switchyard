//! The cases of the Mac's ConnectorRulesTests.

use super::*;
use chrono::{DateTime, TimeZone, Utc};
use serde_json::json;
use switchyard_proto::{ConnectorState, ConnectorStatus, Settings, SourceKind};

use Action::{CheckAgain, CheckNow, Connect, Disconnect, Edit, ReplaceToken};

fn entry(name: &str, state: ConnectorState) -> ConnectorStatus {
    ConnectorStatus {
        name: name.into(),
        is_set: state != ConnectorState::NotSet,
        state,
        ..ConnectorStatus::default()
    }
}

fn now() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 23, 16, 0, 0).unwrap()
}

fn shown(service: Service, status: &ConnectorStatus) -> Card {
    card(service, status, true, &now())
}

#[test]
fn the_card_says_the_state_in_the_listed_words() {
    let not_set = shown(Service::Jira, &entry("jira", ConnectorState::NotSet));
    assert_eq!(not_set.words, "Not connected");
    assert_eq!(not_set.actions, [Connect]);
    assert_eq!(not_set.shape, Shape::Empty);

    let mut connected = entry("jira", ConnectorState::Connected);
    connected.account = Some("Sam Example".into());
    connected.place = Some("acme.atlassian.net".into());
    let card = shown(Service::Jira, &connected);
    assert_eq!(card.words, "Connected as Sam Example · acme.atlassian.net");
    assert_eq!(card.actions, [Edit, Disconnect]);
    assert_eq!(card.shape, Shape::Filled);
    assert_eq!(card.note, None);
    connected.account = None;
    connected.place = Some(String::new());
    assert_eq!(shown(Service::Jira, &connected).words, "Connected");

    connected.problem = Some("Error in the JQL query.".into());
    let wrong = shown(Service::Jira, &connected);
    assert_eq!(wrong.shape, Shape::Warning);
    assert_eq!(
        wrong.note.as_deref(),
        Some("Jira does not accept the query: Error in the JQL query.")
    );
    assert_eq!(shown(Service::Github, &connected).note, None);

    let mut refused = entry("github", ConnectorState::Refused);
    let card = shown(Service::Github, &refused);
    assert_eq!(card.words, "GitHub no longer accepts this token.");
    assert_eq!(card.actions, [ReplaceToken, Disconnect]);
    assert_eq!(card.shape, Shape::Warning);
    refused.problem = Some("Jira no longer accepts this email and token.".into());
    assert_eq!(
        shown(Service::Jira, &refused).words,
        "Jira no longer accepts this email and token."
    );

    let mut unchecked = entry("slack", ConnectorState::Unchecked);
    unchecked.is_set = true;
    let card = shown(Service::Slack, &unchecked);
    assert_eq!(card.words, "Saved, not checked yet");
    assert_eq!(card.actions, [CheckNow, Edit, Disconnect]);
    assert_eq!(card.shape, Shape::Empty);
}

#[test]
fn missing_permissions_are_named_in_plain_words() {
    let mut status = entry("slack", ConnectorState::Incomplete);
    status.account = Some("sam".into());
    let cases: &[(&[&str], &str)] = &[
        (
            &["channels:history"],
            "Connected as sam, but it may not read messages in public channels (channels:history).",
        ),
        (
            &["reactions:read", "users:read"],
            "Connected as sam, but it may not read your reactions (reactions:read) and people's names (users:read).",
        ),
        (
            &["repo", "reactions:read", "other"],
            "Connected as sam, but it may not read your private repositories (repo), your reactions (reactions:read) and other.",
        ),
    ];
    for (missing, words) in cases {
        status.missing = missing.iter().map(|s| s.to_string()).collect();
        let card = shown(Service::Slack, &status);
        assert_eq!(card.words, *words);
        assert_eq!(card.actions, [ReplaceToken, Disconnect]);
    }
    status.missing.clear();
    status.account = None;
    assert_eq!(
        shown(Service::Slack, &status).words,
        "Connected, but it lacks a permission."
    );
    status.problem = Some("It may only read.".into());
    assert_eq!(shown(Service::Slack, &status).words, "It may only read.");
}

#[test]
fn unreachable_says_when_it_last_worked() {
    let mut status = entry("slack", ConnectorState::Unreachable);
    assert_eq!(
        shown(Service::Slack, &status).words,
        "Slack cannot be reached."
    );
    assert_eq!(
        shown(Service::Slack, &status).actions,
        [CheckAgain, Edit, Disconnect]
    );
    status.worked_at = Some(Utc.with_ymd_and_hms(2026, 12, 23, 14, 5, 0).unwrap());
    assert_eq!(
        shown(Service::Slack, &status).words,
        "Slack cannot be reached. Last worked 14:05."
    );
    status.worked_at = Some(Utc.with_ymd_and_hms(2026, 12, 22, 14, 5, 0).unwrap());
    status.problem = Some("Slack cannot be reached: it did not answer in time".into());
    assert_eq!(
        shown(Service::Slack, &status).words,
        "Slack cannot be reached: it did not answer in time. Last worked 22 Dec, 14:05."
    );
}

#[test]
fn a_core_that_cannot_check_shows_only_whether_a_token_is_there() {
    let mut status = entry("github", ConnectorState::Unchecked);
    status.is_set = true;
    let saved = card(Service::Github, &status, false, &now());
    assert_eq!(saved.words, "Saved, not checked");
    assert_eq!(saved.actions, [Edit]);
    status.is_set = false;
    let empty = card(Service::Github, &status, false, &now());
    assert_eq!(empty.words, "Not connected");
    assert_eq!(empty.actions, [Connect]);
    assert_eq!(shown(Service::Github, &status).words, "Not connected");
}

#[test]
fn a_state_of_a_newer_core_reads_as_unchecked() {
    let mut list = json!([{"name": "jira", "is_set": true, "state": "frozen"},
                          {"name": "github", "is_set": true, "state": "refused"}]);
    tolerate_states(&mut list);
    let list: Vec<ConnectorStatus> = serde_json::from_value(list).unwrap();
    assert_eq!(list[0].state, ConnectorState::Unchecked);
    assert_eq!(list[1].state, ConnectorState::Refused);
}

#[test]
fn a_pasted_token_loses_white_space_and_what_cannot_be_seen() {
    for pasted in [
        " ghp_abc123 ",
        "ghp_abc123\n",
        "ghp_\r\nabc123\t",
        "\u{FEFF}ghp_abc123\u{200B}",
        "ghp_\u{2060}abc\u{00A0}123",
        "gh\u{00AD}p_abc123",
        "\u{202A}ghp_abc123\u{202C}",
        "ghp_abc123\u{0}",
    ] {
        assert_eq!(clean_token(pasted), "ghp_abc123", "{pasted:?}");
    }
    assert_eq!(clean_token("ATATT3x-_=.é"), "ATATT3x-_=.é");
}

#[test]
fn a_pasted_site_becomes_its_host() {
    for (pasted, host) in [
        (
            "https://team.atlassian.net/jira/your-work",
            "team.atlassian.net",
        ),
        ("http://team.atlassian.net", "team.atlassian.net"),
        ("team.atlassian.net/", "team.atlassian.net"),
        (" Team.Atlassian.NET ", "team.atlassian.net"),
        ("team", "team.atlassian.net"),
        ("team.atlassian.net?x#y", "team.atlassian.net"),
        ("sam@team.atlassian.net", "team.atlassian.net"),
        ("team.atlassian.net@evil.example/x", "evil.example"),
        (
            "https://jira.acme.example:8443/jira",
            "jira.acme.example:8443",
        ),
        ("team.atlassian.net.", "team.atlassian.net"),
        ("team\u{200B}.atlassian.net", "team.atlassian.net"),
        ("", ""),
        ("https://", ""),
    ] {
        assert_eq!(clean_site(pasted), host, "{pasted:?}");
    }
}

#[test]
fn a_site_is_cut_to_its_host_when_pasted_but_not_while_typed() {
    assert_eq!(
        site_after_paste("", "https://team.atlassian.net/x").as_deref(),
        Some("team.atlassian.net")
    );
    // Typed, one character at a time.
    assert_eq!(site_after_paste("https:", "https:/"), None);
    assert_eq!(site_after_paste("", "team.atlassian.net"), None);
}

#[test]
fn the_query_and_the_count() {
    assert_eq!(query_or_default("  \n"), Settings::default().jira_jql);
    assert_eq!(query_or_default("project = A"), "project = A");
    assert_eq!(ticket_count(1), "Finds 1 ticket");
    assert_eq!(ticket_count(23), "Finds 23 tickets");
    assert_eq!(ticket_count(0), "Finds 0 tickets");
}

fn form(service: Service, mode: Mode) -> Form {
    Form::new(service, mode, mode != Mode::Connect, true)
}

#[test]
fn the_form_asks_for_what_the_service_needs() {
    assert_eq!(
        Service::Jira.fields(),
        [Field::Site, Field::Email, Field::Token]
    );
    for service in [Service::Github, Service::Slack, Service::Onepassword] {
        assert_eq!(service.fields(), [Field::Token]);
    }
    let mut jira = form(Service::Jira, Mode::Connect);
    assert_eq!(jira.first_empty_field(), Some(Field::Site));
    jira.site = "team".into();
    assert_eq!(jira.first_empty_field(), Some(Field::Email));
    jira.email = "sam@example.com".into();
    assert_eq!(jira.first_empty_field(), Some(Field::Token));
    assert!(!jira.can_submit());
    jira.token = "t".into();
    assert_eq!(jira.first_empty_field(), None);
    assert!(jira.can_submit());
    jira.token.clear();
    jira.mode = Mode::Edit;
    jira.has_saved_token = true;
    assert!(jira.can_submit(), "editing keeps the saved token");
    jira.mode = Mode::Replace;
    assert!(!jira.can_submit());
    jira.mode = Mode::Edit;
    jira.has_saved_token = false;
    assert!(!jira.can_submit());
}

#[test]
fn the_words_of_the_form_and_what_it_sends() {
    let mut jira = form(Service::Jira, Mode::Connect);
    assert_eq!(jira.title(), "Connect Jira");
    assert_eq!(jira.submit_title(), "Check and save");
    assert_eq!(jira.token_hint(), None);
    jira.mode = Mode::Edit;
    jira.has_saved_token = true;
    assert_eq!(jira.title(), "Edit Jira");
    assert_eq!(
        jira.token_hint(),
        Some("Leave empty to keep the present token")
    );
    jira.mode = Mode::Replace;
    assert_eq!(jira.title(), "Replace the Jira token");
    jira.checks = false;
    assert_eq!(jira.submit_title(), "Save");

    jira.site = "https://Team.atlassian.net/x".into();
    jira.email = " sam@example.com ".into();
    jira.token = " tok\n".into();
    assert_eq!(
        jira.request(false).params(),
        json!({"name": "jira", "token": "tok", "site": "team.atlassian.net", "email": "sam@example.com"})
    );
    jira.token.clear();
    assert!(jira.request(false).params().get("token").is_none());
    let mut github = form(Service::Github, Mode::Connect);
    github.token = "tok".into();
    github.site = "left over".into();
    assert_eq!(
        github.request(true).params(),
        json!({"name": "github", "token": "tok", "unchecked": true})
    );
}

#[test]
fn printing_shows_no_token() {
    let mut jira = form(Service::Jira, Mode::Connect);
    jira.token = "tok-do-not-print".into();
    let request = jira.request(false);
    let mut state = FormState::new(jira.clone());
    state.failed(
        &crate::RpcError::Refused {
            field: "token".into(),
            message: "tok-do-not-print is not accepted".into(),
        },
        "tok-do-not-print",
    );
    for printed in [
        format!("{jira:?}"),
        format!("{request:?}"),
        format!("{state:?}"),
    ] {
        assert!(!printed.contains("do-not-print"), "{printed}");
    }
    assert_eq!(
        state.failure,
        Some(Failure::Field(Field::Token, "••• is not accepted".into()))
    );
}

#[test]
fn an_error_of_core_belongs_to_a_field_of_the_form() {
    for (sent, service, field) in [
        ("token", Service::Jira, Field::Token),
        ("site", Service::Jira, Field::Site),
        ("email", Service::Jira, Field::Email),
        ("site", Service::Github, Field::Token),
        ("something_new", Service::Jira, Field::Token),
    ] {
        assert_eq!(service.field_of(sent), field, "{sent}");
    }
}

#[test]
fn only_unreachable_offers_to_save_unchecked_and_editing_clears_the_failure() {
    let mut full = form(Service::Github, Mode::Connect);
    full.token = "tok".into();
    let mut state = FormState::new(full);
    assert!(state.begin(false).is_some());
    assert!(state.checking);
    assert!(state.begin(false).is_none(), "one check at a time");
    state.edited();
    assert!(state.checking);
    let unreachable = crate::RpcError::Rpc {
        code: switchyard_proto::error_code::CONNECTOR_UNREACHABLE,
        message: "GitHub cannot be reached.".into(),
    };
    state.failed(&unreachable, "tok");
    assert!(!state.checking);
    assert!(state.offers_unchecked());
    state.edited();
    assert_eq!(state.failure, None);
    assert!(!state.offers_unchecked());
    state.begin(false);
    state.failed(&crate::RpcError::Disconnected, "tok");
    assert!(matches!(state.failure, Some(Failure::Other(_))));
    assert!(!state.offers_unchecked());
    state.close();
    assert!(state.form.token.is_empty());
    assert!(state.begin(false).is_none());
}

#[test]
fn a_query_answer_counts_only_for_the_query_shown() {
    let mut test = JqlTest::default();
    let first = test.start();
    assert!(test.running);
    test.edited();
    assert!(!test.running);
    assert!(!test.accepts(first));
    let second = test.start();
    let third = test.start();
    assert!(!test.accepts(second));
    assert!(test.accepts(third));
    assert!(!test.running);
}

#[test]
fn the_links_to_make_a_token() {
    assert_eq!(
        Service::Jira.token_page(),
        "https://id.atlassian.com/manage-profile/security/api-tokens"
    );
    assert_eq!(
        Service::Github.token_page(),
        "https://github.com/settings/tokens/new?description=Switchyard&scopes=repo"
    );
    assert_eq!(
        Service::Onepassword.token_page(),
        "https://developer.1password.com/docs/service-accounts/get-started"
    );
    assert_eq!(
        Service::Slack.token_page(),
        "https://api.slack.com/apps?new_app=1&manifest_yaml=display_information%3A%0A%20%20name%3A%20Switchyard%0Aoauth_config%3A%0A%20%20scopes%3A%0A%20%20%20%20user%3A%0A%20%20%20%20%20%20-%20reactions%3Aread%0A%20%20%20%20%20%20-%20channels%3Ahistory%0A%20%20%20%20%20%20-%20groups%3Ahistory%0A%20%20%20%20%20%20-%20im%3Ahistory%0A%20%20%20%20%20%20-%20mpim%3Ahistory%0A%20%20%20%20%20%20-%20users%3Aread%0A%20%20%20%20%20%20-%20channels%3Aread%0A%20%20%20%20%20%20-%20groups%3Aread%0A%20%20%20%20%20%20-%20chat%3Awrite%0A"
    );
}

#[test]
fn a_source_that_is_on_and_needs_the_owner_is_a_row() {
    let mut jira = entry("jira", ConnectorState::Connected);
    jira.problem = Some("Bad query.".into());
    let mut github = entry("github", ConnectorState::Refused);
    github.problem = Some("GitHub did not accept this token.".into());
    let slack = entry("slack", ConnectorState::Incomplete);
    let list = vec![
        entry("onepassword", ConnectorState::Refused),
        slack,
        github,
        jira,
    ];
    let all = [SourceKind::Jira, SourceKind::Github, SourceKind::Slack];
    let rows = source_problems(&list, &all, &now());
    assert_eq!(
        rows.iter().map(|r| r.line()).collect::<Vec<_>>(),
        [
            "Jira does not accept the query: Bad query.",
            "GitHub did not accept this token.",
            "Slack: Connected, but it lacks a permission.",
        ]
    );
    assert_eq!(rows[1].button(), "Open GitHub settings");
    assert_eq!(
        source_problems(&list, &[SourceKind::Slack], &now()).len(),
        1
    );
    for state in [
        ConnectorState::NotSet,
        ConnectorState::Connected,
        ConnectorState::Unreachable,
        ConnectorState::Unchecked,
    ] {
        assert!(source_problems(&[entry("github", state)], &all, &now()).is_empty());
    }
}

#[test]
fn the_state_colours_can_be_read() {
    for ink in INKS {
        for background in LIGHT_BACKGROUNDS {
            assert!(contrast(ink.light, background) >= 4.5, "{} light", ink.name);
        }
        for background in DARK_BACKGROUNDS {
            assert!(contrast(ink.dark, background) >= 4.5, "{} dark", ink.name);
        }
    }
}

#[test]
fn only_what_was_changed_is_saved_on_top_of_what_is_stored_now() {
    let base = Settings {
        enabled_sources: vec![SourceKind::Jira],
        ..Settings::default()
    };
    // Since the page was made, a connect stored a site and turned GitHub on.
    let fresh = Settings {
        enabled_sources: vec![SourceKind::Jira, SourceKind::Github],
        jira_base_url: "https://new.atlassian.net".into(),
        jira_email: "new@example.com".into(),
        ..base.clone()
    };
    let mut draft = base.clone();
    assert!(settings_to_save(&draft, &base, &fresh).is_empty());
    draft.poll_interval_seconds = 300;
    let changes = settings_to_save(&draft, &base, &fresh);
    assert_eq!(
        serde_json::Value::Object(changes),
        json!({"poll_interval_seconds": 300})
    );
    // Each source on its own.
    draft.poll_interval_seconds = base.poll_interval_seconds;
    draft.enabled_sources = vec![SourceKind::Slack];
    let changes = settings_to_save(&draft, &base, &fresh);
    assert_eq!(
        serde_json::Value::Object(changes),
        json!({"enabled_sources": ["github", "slack"]})
    );
}

#[test]
fn an_older_list_does_not_win_over_a_newer_answer() {
    let mut state = crate::state::AppState::default();
    state.take_connectors(
        1,
        crate::state::Connectors::Loaded(vec![entry("jira", ConnectorState::NotSet)]),
    );
    state.take_connector(3, entry("jira", ConnectorState::Connected));
    state.take_connectors(
        2,
        crate::state::Connectors::Loaded(vec![entry("jira", ConnectorState::NotSet)]),
    );
    assert_eq!(
        state.connectors,
        crate::state::Connectors::Loaded(vec![entry("jira", ConnectorState::Connected)])
    );
}
