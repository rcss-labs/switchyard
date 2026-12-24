use super::*;
use switchyard_proto::error_code;

fn item(id: &str) -> SourceItem {
    let mut item = crate::testing::sample_data()
        .inbox
        .into_iter()
        .find(|i| i.id == "item-do-4710")
        .unwrap();
    item.id = id.into();
    item
}

fn check(id: &str) -> TicketCheck {
    TicketCheck {
        item_id: id.into(),
        state: ReadyState::Ready,
        found: vec!["Steps to reproduce".into()],
        missing: vec!["The region".into(), "The account".into()],
        question: Some("Which region and account?".into()),
        ask: Some(ReadyAsk {
            whom: Some("Dana".into()),
            action: Some("comment".into()),
            blocked: None,
        }),
        asked_at: None,
        checked_at: None,
        problem: None,
    }
}

#[test]
fn an_item_is_looked_at_once_until_it_changes() {
    let mut asks = Asks::default();
    let mut jira = item("a");
    assert!(asks.should_look(&jira));
    assert!(!asks.should_look(&jira));
    jira.updated_at += chrono::TimeDelta::seconds(1);
    assert!(asks.should_look(&jira));
    asks.look_again();
    assert!(asks.should_look(&jira));
    // A Slack item only with its summary ready.
    let mut slack = item("s");
    slack.source = SourceKind::Slack;
    slack.detail = None;
    assert_eq!(stamp(&slack), None);
    assert!(!asks.should_look(&slack));
    slack.detail = Some(ItemDetail {
        digest: Some(Digest {
            state: DigestState::Ready,
            problem: None,
        }),
        ..ItemDetail::default()
    });
    assert!(asks.should_look(&slack));
}

/// The app with this check, the item still in the inbox.
fn state(check: &TicketCheck) -> AppState {
    let mut state = AppState {
        capabilities: vec!["ticket_check".into()],
        settings: Some(Settings::default()),
        ..AppState::default()
    };
    state.inbox = vec![item(&check.item_id)];
    state
        .ticket_checks
        .insert(check.item_id.clone(), check.clone());
    state
}

#[test]
fn a_question_that_has_no_card_any_more_does_not_count() {
    let mut asks = Asks::default();
    let c = check("a");
    asks.set_text(&c, "Which region?");
    assert!(asks.has_typed_text(&state(&c)));
    let mut off = state(&c);
    off.settings.as_mut().unwrap().ticket_check = false;
    assert!(!asks.has_typed_text(&off), "the setting is off");
}

#[test]
fn a_changed_question_is_held_when_its_ticket_leaves_and_until_discarded() {
    let mut asks = Asks::default();
    let c = check("a");
    let mut gone = state(&c);
    gone.inbox = vec![];
    assert!(!asks.holds("a", &gone), "nothing typed");
    asks.set_text(&c, "Which region?");
    assert!(asks.holds("a", &gone));
    assert!(asks.has_typed_text(&gone), "the item left the inbox");
    asks.name_item("a", "Fix the gateway");
    assert_eq!(asks.unsent(&gone), ["Fix the gateway"]);
    asks.discard("a");
    assert!(!asks.holds("a", &gone) && !asks.has_typed_text(&gone));
}

#[test]
fn the_card_keeps_the_question_that_was_sent() {
    let mut asks = Asks::default();
    let mut c = check("a");
    asks.set_text(&c, "Which region, please?");
    asks.begin(&c);
    asks.sent("a", Ok(()));
    c.asked_at = Some(Utc::now());
    let text = asks.card(Some(&c)).unwrap().text;
    assert_eq!(text.as_deref(), Some("Which region, please?"));
    // A later check that was not asked shows its own.
    c.asked_at = None;
    let text = asks.card(Some(&c)).unwrap().text;
    assert_eq!(text.as_deref(), Some("Which region and account?"));
}

#[test]
fn the_headline_counts_what_is_missing() {
    let asks = Asks::default();
    let mut c = check("a");
    assert_eq!(asks.card(Some(&c)).unwrap().headline, "2 things missing");
    c.missing.truncate(1);
    assert_eq!(asks.card(Some(&c)).unwrap().headline, "1 thing missing");
    c.missing.clear();
    let ready = asks.card(Some(&c)).unwrap();
    assert_eq!(ready.headline, "Ready");
    assert_eq!((ready.text, ready.can_ask), (None, false));
    c.state = ReadyState::Working;
    assert_eq!(asks.card(Some(&c)).unwrap().headline, "Checking\u{2026}");
    c.state = ReadyState::Failed;
    c.problem = Some("No program.".into());
    let failed = asks.card(Some(&c)).unwrap();
    assert_eq!(
        (failed.headline.as_str(), failed.problem.as_deref()),
        ("Not checked", Some("No program."))
    );
    c.state = ReadyState::Off;
    assert_eq!(asks.card(Some(&c)), None);
    assert_eq!(asks.card(None), None);
}

#[test]
fn a_question_is_sent_once_with_the_changed_words_and_kept_when_it_fails() {
    let mut asks = Asks::default();
    let c = check("a");
    assert!(!asks.has_typed_text(&state(&c)));
    asks.set_text(&c, "Which region?");
    assert!(asks.has_typed_text(&state(&c)));
    let sent = asks.begin(&c).unwrap();
    assert_eq!(
        (
            sent.id.as_str(),
            sent.action.as_str(),
            sent.value.as_deref(),
            sent.asks
        ),
        ("a", "comment", Some("Which region?"), true)
    );
    assert_eq!(asks.begin(&c), None, "a double click");
    assert!(asks.card(Some(&c)).unwrap().sending);
    let refused = RpcError::Rpc {
        code: error_code::CONNECTOR_UNREACHABLE,
        message: "Jira said no.".into(),
    };
    asks.sent("a", Err(&refused));
    let card = asks.card(Some(&c)).unwrap();
    assert_eq!(card.text.as_deref(), Some("Which region?"));
    assert_eq!(card.error.as_deref(), Some("Jira said no."));
    // Nobody knows whether it arrived.
    asks.begin(&c);
    asks.sent("a", Err(&RpcError::TimedOut));
    assert!(asks
        .card(Some(&c))
        .unwrap()
        .error
        .unwrap()
        .starts_with("Not sure"));
    asks.begin(&c);
    asks.sent("a", Ok(()));
    assert!(!asks.has_typed_text(&state(&c)));
}

#[test]
fn what_cannot_be_sent_any_more_does_not_count() {
    let mut asks = Asks::default();
    let c = check("a");
    asks.set_text(&c, "Which region?");
    let mut asked = c.clone();
    asked.asked_at = Some(Utc::now());
    let card = asks.card(Some(&asked)).unwrap();
    assert!(!card.can_ask);
    assert_eq!(asks.begin(&asked), None);
    assert!(!asks.has_typed_text(&state(&asked)));
    let mut no_write = c.clone();
    no_write.ask.as_mut().unwrap().action = None;
    no_write.ask.as_mut().unwrap().blocked = Some("The token may only read.".into());
    let card = asks.card(Some(&no_write)).unwrap();
    assert_eq!(
        (card.can_ask, card.blocked.as_deref()),
        (false, Some("The token may only read."))
    );
    assert!(!asks.has_typed_text(&state(&no_write)));
    // Another ticket's card shows its own question.
    assert_eq!(
        asks.card(Some(&check("b"))).unwrap().text.as_deref(),
        Some("Which region and account?")
    );
}
