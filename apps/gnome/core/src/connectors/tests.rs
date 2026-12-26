//! The cases of the Mac's ConnectorRulesTests.

use super::*;
use chrono::{DateTime, TimeZone, Utc};
use serde_json::json;
use switchyard_proto::{
    error_code, ConnectorAccess, ConnectorState, ConnectorStatus, Settings, SourceKind,
};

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
fn an_access_of_a_newer_core_is_left_out_and_the_list_stays() {
    let mut list = json!([{"name": "yumdrake", "is_set": true, "access": "admin"},
                          {"name": "yumdrake_agents", "is_set": true, "access": "changes"}]);
    tolerate_states(&mut list);
    let list: Vec<ConnectorStatus> = serde_json::from_value(list).unwrap();
    assert_eq!(list[0].access, None);
    assert_eq!(list[1].access, Some(ConnectorAccess::Changes));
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
    assert_eq!(jira.hint(Field::Token), None);
    jira.mode = Mode::Edit;
    jira.has_saved_token = true;
    assert_eq!(jira.title(), "Edit Jira");
    assert_eq!(
        jira.hint(Field::Token),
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

fn yumdrake(name: &str, state: ConnectorState) -> ConnectorStatus {
    let mut status = entry(name, state);
    status.account = Some("Sam Example".into());
    status.place = Some("yum.acme.example".into());
    status
}

#[test]
fn the_two_yumdrake_lines_say_their_state_and_disconnect_by_themselves() {
    let cases = [
        (ConnectorState::NotSet, "not connected", vec![Connect]),
        (
            ConnectorState::Connected,
            "connected as Sam Example",
            vec![Edit, Disconnect],
        ),
        (
            ConnectorState::Unchecked,
            "saved, not checked yet",
            vec![CheckNow, Edit, Disconnect],
        ),
        (
            ConnectorState::Refused,
            "Yumdrake no longer accepts this token.",
            vec![ReplaceToken, Disconnect],
        ),
        (
            ConnectorState::Unreachable,
            "Yumdrake cannot be reached.",
            vec![CheckAgain, Edit, Disconnect],
        ),
    ];
    for (service, label) in [
        (Service::Yumdrake, "Inbox"),
        (Service::YumdrakeAgents, "Agents"),
    ] {
        for (state, words, actions) in &cases {
            let card = shown(service, &yumdrake(service.name(), *state));
            assert_eq!(card.words, format!("{label}: {words}"));
            assert_eq!(&card.actions, actions, "{label} {state:?}");
        }
    }
    let mut lacking = yumdrake("yumdrake", ConnectorState::Incomplete);
    lacking.missing = vec!["view_logs".into()];
    assert_eq!(
        shown(Service::Yumdrake, &lacking).words,
        "Inbox: connected as Sam Example, but it may not read run logs (view_logs)."
    );
}

#[test]
fn the_agents_line_says_what_they_may_do_and_the_note_and_a_missing_command() {
    let mut agents = yumdrake("yumdrake_agents", ConnectorState::Connected);
    agents.access = Some(ConnectorAccess::ReadOnly);
    let card = shown(Service::YumdrakeAgents, &agents);
    assert_eq!(card.words, "Agents: connected as Sam Example, read-only");
    assert_eq!((card.info, card.cli_missing), (None, false));
    agents.access = Some(ConnectorAccess::Changes);
    agents.note = Some("Runs that agents start count as yours.".into());
    agents.cli_missing = Some(true);
    let card = shown(Service::YumdrakeAgents, &agents);
    assert_eq!(
        card.words,
        "Agents: connected as Sam Example, may change things"
    );
    assert_eq!(
        card.info.as_deref(),
        Some("Runs that agents start count as yours.")
    );
    assert!(card.cli_missing);
    assert_eq!(card.shape, Shape::Filled, "neither is a problem");
}

#[test]
fn a_yumdrake_address_is_one_server() {
    for (pasted, server) in [
        (
            "https://Yum.Example.com:8443/runs/12?x=1",
            "https://yum.example.com:8443",
        ),
        (
            "https://me:pw@yum.example.com:8443/",
            "https://yum.example.com:8443",
        ),
        (" yum.example.com/ ", "https://yum.example.com"),
        ("http://localhost:18280", "http://localhost:18280"),
        ("http://127.0.0.1:18280/x", "http://127.0.0.1:18280"),
        ("http://[::1]:18280/", "http://[::1]:18280"),
    ] {
        assert_eq!(clean_server(pasted).as_deref(), Some(server), "{pasted}");
    }
    for bad in [
        "",
        "http://yum.example.com",
        "http://localhost.evil.test",
        "http://127.0.0.1.evil.test",
        "ftp://yum.example.com",
        "https://",
        "https://yum.example.com:x",
        "https://a\"b",
    ] {
        assert_eq!(clean_server(bad), None, "{bad}");
    }
}

fn yumdrake_form(site: &str, token: &str, agents: &str) -> Form {
    let mut form = Form::new(Service::Yumdrake, Mode::Connect, false, true);
    form.site = site.into();
    form.token = token.into();
    form.agents_token = agents.into();
    form
}

fn sent(state: &ConnectRequest) -> (&'static str, Option<&str>) {
    (
        state.service.name(),
        state.token.as_ref().map(Secret::expose),
    )
}

#[test]
fn the_yumdrake_form_sends_the_owners_login_first_then_the_agents() {
    let mut state = FormState::new(yumdrake_form("https://Yum.Example.com/x", "mine", "theirs"));
    let first = state.begin(false).unwrap();
    assert_eq!(sent(&first), ("yumdrake", Some("mine")));
    assert_eq!(first.site.as_deref(), Some("https://yum.example.com"));
    assert_eq!(first.email, None);
    let second = state.succeeded().unwrap();
    assert_eq!(sent(&second), ("yumdrake_agents", Some("theirs")));
    assert_eq!(second.site, first.site);
    assert_eq!(state.succeeded(), None);
}

#[test]
fn either_yumdrake_login_works_without_the_other() {
    let mut owner = FormState::new(yumdrake_form("yum.example.com", "mine", ""));
    assert_eq!(sent(&owner.begin(false).unwrap()).0, "yumdrake");
    assert_eq!(owner.succeeded(), None);
    let mut agents = FormState::new(yumdrake_form("yum.example.com", "", "theirs"));
    assert_eq!(sent(&agents.begin(false).unwrap()).0, "yumdrake_agents");
    assert_eq!(agents.succeeded(), None);
    assert!(!yumdrake_form("yum.example.com", "", "").can_submit());
    assert!(!yumdrake_form("", "mine", "").can_submit());
}

#[test]
fn a_refusal_of_one_yumdrake_login_keeps_what_was_typed_and_names_it() {
    let mut state = FormState::new(yumdrake_form("yum.example.com", "mine", "mine"));
    state.begin(false).unwrap();
    state.succeeded().unwrap();
    state.failed(
        &RpcError::Refused {
            field: "token".into(),
            message: "Agents need a token of their own.".into(),
        },
        "mine",
    );
    assert_eq!(
        state.failure,
        Some(Failure::Field(
            Field::AgentsToken,
            "Agents: Agents need a token of their own.".into()
        ))
    );
    assert_eq!(
        (state.form.token.as_str(), state.form.agents_token.as_str()),
        ("mine", "mine")
    );
    // Sent again, only what is still to do goes.
    state.form.agents_token = "other".into();
    state.edited();
    assert_eq!(
        sent(&state.begin(false).unwrap()),
        ("yumdrake_agents", Some("other"))
    );

    let mut state = FormState::new(yumdrake_form("yum.example.com", "mine", "theirs"));
    state.begin(false).unwrap();
    state.failed(
        &RpcError::Rpc {
            code: error_code::CONNECTOR_UNREACHABLE,
            message: "Yumdrake cannot be reached.".into(),
        },
        "mine",
    );
    assert_eq!(
        state.failure,
        Some(Failure::Unreachable(
            "Inbox: Yumdrake cannot be reached.".into()
        ))
    );
    assert!(state.offers_unchecked());
}

#[test]
fn an_edited_yumdrake_form_sends_what_changed_and_a_new_address_needs_both_again() {
    let saved = |token: &str, agents: &str, site: &str| {
        let mut form = yumdrake_form(site, token, agents);
        form.mode = Mode::Edit;
        form.saved_site = "https://yum.example.com".into();
        (form.has_saved_token, form.has_saved_agents) = (true, true);
        form
    };
    let calls = |form: Form| {
        let mut state = FormState::new(form);
        let mut out = vec![];
        let mut next = state.begin(false);
        while let Some(request) = next {
            out.push((
                request.service.name(),
                request.token.map(|t| t.expose().to_string()),
            ));
            next = state.succeeded();
        }
        out
    };
    assert_eq!(
        calls(saved("", "new", "https://yum.example.com")),
        [("yumdrake_agents", Some("new".to_string()))]
    );
    // Nothing typed: the saved logins are checked again.
    assert_eq!(
        calls(saved("", "", "https://yum.example.com")),
        [("yumdrake", None), ("yumdrake_agents", None)]
    );
    // At a new address the saved token of the other login is not sent for Core to refuse.
    assert_eq!(
        calls(saved("new", "", "https://other.example.com")),
        [("yumdrake", Some("new".to_string()))]
    );
}

#[test]
fn replacing_one_yumdrake_token_wants_that_one() {
    let mut form = yumdrake_form("yum.example.com", "", "");
    form.mode = Mode::Replace;
    form.wanted = Some(Field::AgentsToken);
    form.saved_site = "https://yum.example.com".into();
    (form.has_saved_token, form.has_saved_agents) = (true, true);
    assert!(!form.can_submit());
    assert_eq!(form.hint(Field::AgentsToken), None);
    assert_eq!(
        form.hint(Field::Token),
        Some("Leave empty to keep the present token")
    );
    form.agents_token = "new".into();
    assert!(form.can_submit());
    assert_eq!(form.first_empty_field(), None);
}

#[test]
fn a_refused_yumdrake_login_is_a_problem_of_the_inbox_only_for_the_owners() {
    let list = [
        yumdrake("yumdrake", ConnectorState::Refused),
        yumdrake("yumdrake_agents", ConnectorState::Refused),
    ];
    let problems = source_problems(&list, &[SourceKind::Yumdrake], &now());
    assert_eq!(problems.len(), 1);
    assert_eq!(problems[0].line(), "Yumdrake no longer accepts this token.");
    assert!(source_problems(&list, &[], &now()).is_empty());
}

#[test]
fn an_address_that_is_none_is_said_under_the_server_and_nothing_is_sent() {
    let mut state = FormState::new(yumdrake_form("http://yum.example.com", "mine", ""));
    assert_eq!(state.begin(false), None);
    assert!(!state.checking);
    assert_eq!(
        state.failure,
        Some(Failure::Field(Field::Site, ADDRESS_PROBLEM.into()))
    );
}

#[test]
fn the_agents_token_is_optional_until_one_is_saved() {
    let mut form = yumdrake_form("yum.example.com", "", "");
    assert_eq!(form.hint(Field::AgentsToken), Some("Optional"));
    assert_eq!(form.hint(Field::Token), None);
    form.has_saved_agents = true;
    form.saved_site = "https://yum.example.com".into();
    assert_eq!(
        form.hint(Field::AgentsToken),
        Some("Leave empty to keep the present token")
    );
}

#[test]
fn a_saved_token_is_kept_only_for_the_server_it_was_given_for() {
    let mut form = yumdrake_form("https://other.example.com", "", "");
    form.mode = Mode::Edit;
    form.saved_site = "https://yum.example.com".into();
    (form.has_saved_token, form.has_saved_agents) = (true, true);
    for field in [Field::Token, Field::AgentsToken] {
        assert_eq!(
            form.hint(field),
            Some("Enter this token again for the new server")
        );
    }
    assert!(!form.can_submit(), "nothing typed for the new server");
    form.site = "https://YUM.example.com:443/runs".into();
    assert_eq!(
        form.hint(Field::Token),
        Some("Leave empty to keep the present token")
    );
    assert!(form.can_submit());
}

#[test]
fn connect_wants_the_token_of_the_login_it_was_pressed_for() {
    let mut form = yumdrake_form("yum.example.com", "mine", "");
    form.wanted = Some(Field::AgentsToken);
    assert_eq!(form.hint(Field::AgentsToken), None);
    assert!(!form.can_submit());
    assert_eq!(form.first_empty_field(), Some(Field::AgentsToken));
    form.agents_token = "theirs".into();
    assert!(form.can_submit());
}

#[test]
fn the_port_of_the_scheme_is_left_out() {
    for (pasted, server) in [
        ("https://yum.example.com:443/", "https://yum.example.com"),
        ("http://localhost:80", "http://localhost"),
        ("https://yum.example.com:80", "https://yum.example.com:80"),
        ("http://localhost:443", "http://localhost:443"),
    ] {
        assert_eq!(clean_server(pasted).as_deref(), Some(server), "{pasted}");
    }
}

#[test]
fn the_two_lines_are_told_apart_by_name_too() {
    assert_eq!(
        action_name(Disconnect, Service::Yumdrake),
        "Disconnect (Inbox)"
    );
    assert_eq!(
        action_name(Connect, Service::YumdrakeAgents),
        "Connect… (Agents)"
    );
    assert_eq!(action_name(Edit, Service::Jira), "Edit");
}

#[test]
fn a_token_without_view_logs_is_no_broken_source() {
    let mut status = yumdrake("yumdrake", ConnectorState::Incomplete);
    status.missing = vec!["view_logs".into()];
    assert!(source_problems(&[status.clone()], &[SourceKind::Yumdrake], &now()).is_empty());
    status.missing.push("view_runs".into());
    assert_eq!(
        source_problems(&[status], &[SourceKind::Yumdrake], &now()).len(),
        1
    );
}

#[test]
fn the_words_of_help() {
    assert_eq!(
        Service::Yumdrake.permissions(),
        "Your own read-only token. Allow view_logs, so that an agent you start on a run gets its log."
    );
    assert_eq!(
        Service::YumdrakeAgents.permissions(),
        "A token of a service user. A global admin of Yumdrake creates it. Start with read-only."
    );
    assert_eq!(
        YUMDRAKE_HELP,
        "Agents can read every log their token allows. Give view_logs only for environments whose logs an AI may read."
    );
}

/// Every call the form makes until it is done or one is refused at `refuse`.
fn calls_until(state: &mut FormState, refuse: Option<&str>) -> Vec<(String, String, String)> {
    let mut out = vec![];
    let mut next = state.begin(false);
    while let Some(request) = next {
        let name = request.service.name().to_string();
        out.push((
            name.clone(),
            request.site.clone().unwrap_or_default(),
            request
                .token
                .map_or_else(String::new, |t| t.expose().into()),
        ));
        if refuse == Some(name.as_str()) {
            state.failed(&RpcError::Local("no".into()), "");
            break;
        }
        next = state.succeeded();
    }
    out
}

fn call(name: &str, site: &str, token: &str) -> (String, String, String) {
    (name.into(), site.into(), token.into())
}

#[test]
fn a_login_core_took_is_sent_again_once_the_server_went_elsewhere_and_back() {
    let (a, b) = ("https://a.example", "https://b.example");
    let mut state = FormState::new(yumdrake_form(a, "mine", "theirs"));
    calls_until(&mut state, Some("yumdrake_agents"));
    state.form.site = b.into();
    state.edited();
    assert_eq!(
        calls_until(&mut state, Some("yumdrake_agents")),
        [
            call("yumdrake", b, "mine"),
            call("yumdrake_agents", b, "theirs")
        ]
    );
    state.form.site = a.into();
    state.edited();
    // Core holds the owner's token for b now.
    assert_eq!(
        calls_until(&mut state, None),
        [
            call("yumdrake", a, "mine"),
            call("yumdrake_agents", a, "theirs")
        ]
    );
}

#[test]
fn a_login_core_took_is_sent_again_once_its_token_changed_and_back() {
    let a = "https://a.example";
    let mut state = FormState::new(yumdrake_form(a, "one", "theirs"));
    calls_until(&mut state, Some("yumdrake_agents"));
    state.form.token = "two".into();
    state.edited();
    state.form.token = "one".into();
    state.edited();
    assert_eq!(
        calls_until(&mut state, None),
        [
            call("yumdrake", a, "one"),
            call("yumdrake_agents", a, "theirs")
        ]
    );
}

#[test]
fn an_accepted_login_is_kept_at_the_server_it_was_taken_for() {
    let (a, b) = ("https://a.example", "https://b.example");
    let mut form = yumdrake_form(a, "mine", "theirs");
    form.wanted = Some(Field::Token);
    let mut state = FormState::new(form);
    calls_until(&mut state, Some("yumdrake_agents"));
    let keep = Some("Leave empty to keep the present token");
    assert_eq!(state.form.hint(Field::Token), keep);
    state.form.site = b.into();
    state.edited();
    assert_eq!(
        state.form.hint(Field::Token),
        Some("Enter this token again for the new server")
    );
    state.form.site = a.into();
    state.edited();
    assert_eq!(state.form.hint(Field::Token), keep);
}

#[test]
fn no_token_is_remembered_or_shown_once_the_form_is_done_or_closed() {
    let mut state = FormState::new(yumdrake_form("a.example", "mine", "theirs"));
    state.begin(false).unwrap();
    state.succeeded().unwrap();
    state.failed(&RpcError::Local("mine and theirs".into()), "mine");
    let shown = format!("{:?}", state.failure);
    assert!(
        !shown.contains("mine") && !shown.contains("theirs"),
        "{shown}"
    );
    assert!(state.remembers_a_token());
    state.close();
    assert!(!state.remembers_a_token());
    let mut state = FormState::new(yumdrake_form("a.example", "mine", "theirs"));
    calls_until(&mut state, None);
    assert!(!state.remembers_a_token(), "after success");
}

#[test]
fn a_login_that_core_refused_is_not_offered_to_be_kept() {
    for field in [Field::Token, Field::AgentsToken] {
        let mut form = yumdrake_form("yum.example.com", "", "");
        form.mode = Mode::Edit;
        form.saved_site = "https://yum.example.com".into();
        (form.has_saved_token, form.has_saved_agents) = (true, true);
        match field {
            Field::AgentsToken => form.agents_refused = true,
            _ => form.token_refused = true,
        }
        assert_ne!(
            form.hint(field),
            Some("Leave empty to keep the present token")
        );
        // Once Core takes a new one, it is kept like any other.
        match field {
            Field::AgentsToken => form.agents_token = "new".into(),
            _ => form.token = "new".into(),
        }
        let mut state = FormState::new(form);
        calls_until(&mut state, None);
        assert_eq!(
            state.form.hint(field),
            Some("Leave empty to keep the present token")
        );
    }
}

#[test]
fn a_token_that_holds_the_other_one_is_masked_whole() {
    for (mine, theirs) in [("abc", "abc-longer"), ("abc-longer", "abc")] {
        let mut state = FormState::new(yumdrake_form("a.example", mine, theirs));
        state.begin(false).unwrap();
        state.failed(&RpcError::Local("abc-longer and abc".into()), mine);
        let shown = format!("{:?}", state.failure);
        assert!(
            !shown.contains("longer") && !shown.contains("abc"),
            "{shown}"
        );
    }
}

#[test]
fn a_new_server_names_the_login_whose_token_is_still_missing() {
    for (field, whose) in [(Field::Token, "Inbox"), (Field::AgentsToken, "Agents")] {
        let mut form = yumdrake_form("https://other.example.com", "", "");
        form.mode = Mode::Edit;
        form.saved_site = "https://yum.example.com".into();
        (form.has_saved_token, form.has_saved_agents) = (true, true);
        match field {
            Field::Token => form.agents_token = "theirs".into(),
            _ => form.token = "mine".into(),
        }
        let mut state = FormState::new(form);
        state.begin(false).unwrap();
        assert_eq!(state.succeeded(), None);
        let words = format!("{whose}: Enter this token again for the new server");
        assert_eq!(state.failure, Some(Failure::Field(field, words)));
        assert!(!state.checking);
        // Pressed again with nothing more: what Core took is not sent twice.
        assert_eq!(state.begin(false), None);
        assert!(matches!(state.failure, Some(Failure::Field(f, _)) if f == field));
        match field {
            Field::Token => state.form.token = "mine".into(),
            _ => state.form.agents_token = "theirs".into(),
        }
        state.edited();
        let missing = state.begin(false).unwrap();
        assert_eq!(
            sent(&missing).0,
            if field == Field::Token {
                "yumdrake"
            } else {
                "yumdrake_agents"
            }
        );
        assert_eq!(state.succeeded(), None);
        assert_eq!(state.failure, None);
        assert!(!state.remembers_a_token());
    }
}

#[test]
fn an_unchecked_login_with_a_problem_shows_it_under_its_line() {
    let why = "Enter the token again: it was given for another server.";
    for name in ["yumdrake", "yumdrake_agents"] {
        let service = if name == "yumdrake" {
            Service::Yumdrake
        } else {
            Service::YumdrakeAgents
        };
        let mut status = yumdrake(name, ConnectorState::Unchecked);
        assert_eq!(shown(service, &status).note, None);
        assert!(!needs_token(&status));
        status.problem = Some(why.into());
        let card = shown(service, &status);
        assert!(card.words.ends_with("saved, not checked yet"));
        assert_eq!(card.note.as_deref(), Some(why));
        assert!(needs_token(&status));
    }
}

#[test]
fn a_login_that_needs_its_token_again_is_not_saved_without_it() {
    for field in [Field::Token, Field::AgentsToken] {
        let mut form = yumdrake_form("yum.example.com", "", "");
        form.mode = Mode::Edit;
        form.saved_site = "https://yum.example.com".into();
        (form.has_saved_token, form.has_saved_agents) = (true, true);
        match field {
            Field::Token => form.token_stale = true,
            _ => form.agents_stale = true,
        }
        assert_eq!(
            form.hint(field),
            Some("Enter this token again for the new server")
        );
        assert!(!form.can_submit(), "{field:?}");
        assert_eq!(form.first_empty_field(), Some(field));
        match field {
            Field::Token => form.token = "new".into(),
            _ => form.agents_token = "new".into(),
        }
        assert!(form.can_submit());
        let mut state = FormState::new(form);
        state.begin(false).unwrap();
        assert_eq!(state.succeeded(), None);
        assert_eq!(state.failure, None, "taken: nothing more is missing");
    }
}

mod aws {
    use super::*;
    use chrono::Utc;

    fn entry(state: ConnectorState, command: Option<&str>) -> ConnectorStatus {
        ConnectorStatus {
            name: "aws".into(),
            is_set: state != ConnectorState::NotSet,
            state,
            problem: (state != ConnectorState::Connected)
                .then(|| "The SSO login is expired.".into()),
            command: command.map(str::to_string),
            ..ConnectorStatus::default()
        }
    }

    #[test]
    fn the_card_has_no_token_to_edit_or_replace() {
        use Action::*;
        for (state, actions) in [
            (ConnectorState::NotSet, vec![Connect]),
            (ConnectorState::Unchecked, vec![CheckNow, Disconnect]),
            (ConnectorState::Connected, vec![CheckNow, Disconnect]),
            (ConnectorState::Refused, vec![CheckAgain, Disconnect]),
            (ConnectorState::Unreachable, vec![CheckAgain, Disconnect]),
        ] {
            let card = card(Service::Aws, &entry(state, None), true, &Utc::now());
            assert_eq!(card.actions, actions, "{state:?}");
        }
        let unchecked = entry(ConnectorState::Unchecked, None);
        let card = card(Service::Aws, &unchecked, true, &Utc::now());
        assert_eq!(card.words, "Connected, not checked yet");
        let refused = super::card(
            Service::Aws,
            &ConnectorStatus {
                problem: None,
                ..entry(ConnectorState::Refused, None)
            },
            true,
            &Utc::now(),
        );
        assert_eq!(refused.words, "AWS refuses every login.");
        assert!(Service::Aws.fields().is_empty());
        assert_eq!(Service::Aws.title(), "AWS");
        assert_eq!(Service::Aws.source(), Some(SourceKind::Aws));
        let request = ConnectRequest {
            service: Service::Aws,
            token: None,
            site: None,
            email: None,
            unchecked: false,
        };
        assert_eq!(request.params(), json!({"name": "aws"}));
    }

    #[test]
    fn an_expired_login_has_its_own_row_and_no_second_one() {
        let on = [SourceKind::Aws];
        let expired = entry(ConnectorState::Refused, Some("aws sso login --profile a"));
        // The card says the command once, in its own place, and not also under its state.
        assert_eq!(card(Service::Aws, &expired, true, &Utc::now()).note, None);
        assert!(source_problems(&[expired], &on, &Utc::now()).is_empty());
        let refused = entry(ConnectorState::Refused, None);
        let problems = source_problems(&[refused], &on, &Utc::now());
        assert_eq!(problems[0].line(), "AWS: The SSO login is expired.");
    }
}
