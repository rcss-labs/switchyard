//! The offers of the limit line, the agent's menu and the bar of a waiting switch. No GTK.

use app_core::agent_kinds::{self, Kind};
use app_core::limits;
use app_core::switch_offers::{self, BarAction, BarButton, LimitOffer, SwitchBar};
use app_core::testing::sample_data;
use chrono::{Duration, Utc};
use serde_json::{json, Value};
use switchyard_proto::*;

/// An agent that works with Claude Code, with its one engine.
fn working_claude() -> Session {
    let mut session = sample_data().sessions[0].clone();
    session.agent = AgentKind::Claude;
    session.state = SessionState::Running;
    session.engines = vec![];
    session.switching = None;
    session
}

fn option(value: Value) -> SwitchOption {
    serde_json::from_value(value).unwrap()
}

fn engine(value: Value) -> EngineTab {
    serde_json::from_value(value).unwrap()
}

fn name(agent: AgentKind) -> &'static str {
    agent_kinds::name(Kind::from(agent))
}

fn bar_of(session: &Session) -> SwitchBar {
    switch_offers::switch_bar(session).expect("a bar")
}

#[test]
fn at_a_limit_the_other_engines_are_offered() {
    let now = Utc::now();
    let reset = now + Duration::hours(2);
    let options = vec![
        option(json!({"agent": "claude", "available": false,
                      "reason": "This is the engine now."})),
        option(json!({"agent": "opencode", "available": true,
                      "limit_reached": true, "resets_at": reset})),
        option(json!({"agent": "codex", "available": true})),
    ];
    let offers = switch_offers::limit_offers(&working_claude(), &options, now);
    assert_eq!(
        offers,
        vec![
            LimitOffer {
                agent: AgentKind::Codex,
                at_limit: false,
                note: None,
            },
            LimitOffer {
                agent: AgentKind::Opencode,
                at_limit: true,
                note: Some(format!("New at {}", limits::clock(reset, now))),
            },
        ]
    );
}

#[test]
fn an_engine_that_cannot_start_is_not_offered_there() {
    let now = Utc::now();
    let options = vec![
        option(json!({"agent": "codex", "available": false,
                      "reason": "Not installed on this computer."})),
        option(json!({"agent": "opencode", "available": true})),
    ];
    let offers = switch_offers::limit_offers(&working_claude(), &options, now);
    assert_eq!(
        offers,
        vec![LimitOffer {
            agent: AgentKind::Opencode,
            at_limit: false,
            note: None,
        }]
    );
}

#[test]
fn the_menu_offers_the_other_engines() {
    let mut session = working_claude();
    session.engines = vec![engine(json!({"agent": "claude"}))];
    assert!(switch_offers::menu_offers_engines(&session));

    session.engines = vec![
        engine(json!({"agent": "claude"})),
        engine(json!({"agent": "codex"})),
        engine(json!({"agent": "opencode"})),
    ];
    assert!(!switch_offers::menu_offers_engines(&session));

    let mut done = working_claude();
    done.state = SessionState::Done;
    assert!(!switch_offers::menu_offers_engines(&done));
}

#[test]
fn a_waiting_switch_shows_switch_now_and_stay() {
    let mut session = working_claude();
    session.switching = Some(Switching {
        to: AgentKind::Codex,
        phase: SwitchPhase::Finishing,
        gaps: vec![],
        by_itself: false,
    });
    let bar = bar_of(&session);
    let working = name(AgentKind::Claude);
    assert_eq!(
        bar.words,
        format!(
            "{working} is finishing its task, then {} goes on.",
            name(AgentKind::Codex)
        )
    );
    assert_eq!(
        bar.buttons,
        vec![
            BarButton {
                words: "Switch now".into(),
                action: BarAction::SwitchNow,
            },
            BarButton {
                words: format!("Stay with {working}"),
                action: BarAction::Cancel,
            },
        ]
    );
}

#[test]
fn staying_cancels() {
    let mut session = working_claude();
    session.switching = Some(Switching {
        to: AgentKind::Codex,
        phase: SwitchPhase::Finishing,
        gaps: vec![],
        by_itself: false,
    });
    let stay = bar_of(&session)
        .buttons
        .into_iter()
        .find(|button| button.words.starts_with("Stay with"))
        .expect("a Stay button");
    assert_eq!(stay.action, BarAction::Cancel);
}

#[test]
fn the_other_phases_show_the_bar_without_buttons() {
    let mut session = working_claude();
    session.switching = Some(Switching {
        to: AgentKind::Codex,
        phase: SwitchPhase::Stopping,
        gaps: vec![],
        by_itself: false,
    });
    let bar = bar_of(&session);
    assert_eq!(
        bar.words,
        format!("Switching to {}\u{2026}", name(AgentKind::Codex))
    );
    assert!(bar.buttons.is_empty());
}

#[test]
fn a_switch_that_asks_about_gaps_offers_continue_anyway_and_cancel() {
    let mut session = working_claude();
    let gaps = vec!["Codex: 3 messages could not be read.".to_string()];
    session.switching = Some(Switching {
        to: AgentKind::Codex,
        phase: SwitchPhase::Asks,
        gaps: gaps.clone(),
        by_itself: false,
    });
    let bar = bar_of(&session);
    assert_eq!(bar.gaps, gaps);
    assert_eq!(
        bar.buttons,
        vec![
            BarButton {
                words: "Continue anyway".into(),
                action: BarAction::ContinueAnyway,
            },
            BarButton {
                words: "Cancel".into(),
                action: BarAction::Cancel,
            },
        ]
    );
}

#[test]
fn an_engine_whose_reset_has_passed_counts_as_free() {
    let now = Utc::now();
    let options = vec![
        option(
            json!({"agent": "opencode", "available": true, "limit_reached": true,
                      "resets_at": now - Duration::minutes(5)}),
        ),
        option(json!({"agent": "claude", "available": false,
                      "reason": "This is the engine now."})),
        option(json!({"agent": "codex", "available": true})),
    ];
    let offers = switch_offers::limit_offers(&working_claude(), &options, now);
    assert_eq!(
        offers,
        vec![
            LimitOffer {
                agent: AgentKind::Opencode,
                at_limit: false,
                note: None,
            },
            LimitOffer {
                agent: AgentKind::Codex,
                at_limit: false,
                note: None,
            },
        ]
    );
}

#[test]
fn an_engine_at_its_limit_without_a_reset_time_is_last_and_says_so() {
    let now = Utc::now();
    let options = vec![
        option(json!({"agent": "opencode", "available": true, "limit_reached": true})),
        option(json!({"agent": "claude", "available": false,
                      "reason": "This is the engine now."})),
        option(json!({"agent": "codex", "available": true})),
    ];
    let offers = switch_offers::limit_offers(&working_claude(), &options, now);
    assert_eq!(
        offers,
        vec![
            LimitOffer {
                agent: AgentKind::Codex,
                at_limit: false,
                note: None,
            },
            LimitOffer {
                agent: AgentKind::Opencode,
                at_limit: true,
                note: Some("At its limit".into()),
            },
        ]
    );
}

#[test]
fn a_call_that_keeps_failing_is_asked_less_and_less_often() {
    let pauses: Vec<u64> = (1..=7)
        .map(|failures| switch_offers::retry_pause(failures).as_secs())
        .collect();
    assert_eq!(pauses, [5, 10, 20, 40, 60, 60, 60]);
}

/// "+" offers the engines without a tab, one at its own limit last, with what is known of it.
#[test]
fn the_menu_offers_an_engine_at_its_limit_last() {
    let now = Utc::now();
    let reset = now + Duration::hours(2);
    let options = vec![
        option(json!({"agent": "claude", "available": true, "has_tab": true})),
        option(json!({"agent": "codex", "available": true, "limit_reached": true})),
        option(json!({"agent": "opencode", "available": true})),
    ];
    let shown = |options: &[SwitchOption]| -> Vec<(AgentKind, Option<String>)> {
        switch_offers::menu_offers(options, now)
            .into_iter()
            .map(|(option, note)| (option.agent, note))
            .collect()
    };
    assert_eq!(
        shown(&options),
        vec![
            (AgentKind::Opencode, None),
            (AgentKind::Codex, Some("At its limit".into())),
        ]
    );
    let timed = vec![option(json!({"agent": "codex", "available": true,
                                   "limit_reached": true, "resets_at": reset}))];
    assert_eq!(
        shown(&timed),
        vec![(
            AgentKind::Codex,
            Some(format!("New at {}", limits::clock(reset, now)))
        )]
    );
}
