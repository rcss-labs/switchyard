//! What the limit line and the bar of a waiting switch offer (docs/api.md, "Switching the engine"),
//! and when the agent's menu offers the choice of an engine. No GTK and no I/O.

use crate::agent_kinds::{self, Kind};
use crate::engine_switch::tabs;
use crate::limits;
use chrono::{DateTime, Utc};
use switchyard_proto::{AgentKind, Session, SessionState, SwitchOption, SwitchPhase};

/// One engine that the limit line offers. `note` is set when its own limit is reached: when it is
/// new, or that it is at its limit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LimitOffer {
    pub agent: AgentKind,
    /// Its own limit is reached: it is offered last, and the owner may still choose it.
    pub at_limit: bool,
    pub note: Option<String>,
}

/// The engines that the limit line offers: those that can start and are not the working one, in
/// Core's order, and those at their own limit last.
pub fn limit_offers(
    session: &Session,
    options: &[SwitchOption],
    now: DateTime<Utc>,
) -> Vec<LimitOffer> {
    let working = agent_kinds::kind_of(session);
    let usable = options
        .iter()
        .filter(|option| option.available && Kind::from(option.agent) != working);
    at_limit_last(usable, now)
        .map(|option| LimitOffer {
            agent: option.agent,
            at_limit: still_at_limit(option, now),
            note: limit_note(option, now),
        })
        .collect()
}

/// The engines that "+" offers, those without a tab, with what is said of one at its own limit.
pub fn menu_offers(
    options: &[SwitchOption],
    now: DateTime<Utc>,
) -> Vec<(&SwitchOption, Option<String>)> {
    at_limit_last(options.iter().filter(|option| !option.has_tab), now)
        .map(|option| (option, limit_note(option, now)))
        .collect()
}

/// An engine whose reset has passed is free again, so it is ordered with the others.
fn still_at_limit(option: &SwitchOption, now: DateTime<Utc>) -> bool {
    option.limit_reached && option.resets_at.is_none_or(|at| at > now)
}

fn at_limit_last<'a>(
    options: impl Iterator<Item = &'a SwitchOption>,
    now: DateTime<Utc>,
) -> impl Iterator<Item = &'a SwitchOption> {
    let (free, at_limit): (Vec<_>, Vec<_>) =
        options.partition(|option| !still_at_limit(option, now));
    free.into_iter().chain(at_limit)
}

fn limit_note(option: &SwitchOption, now: DateTime<Utc>) -> Option<String> {
    still_at_limit(option, now).then(|| match option.resets_at {
        Some(at) => format!("New at {}", limits::clock(at, now)),
        None => "At its limit".into(),
    })
}

/// Whether the agent is in a state in which its engine can be switched: it runs, waits or has failed.
pub fn can_switch(session: &Session) -> bool {
    matches!(
        session.state,
        SessionState::Running | SessionState::WaitingOnMe | SessionState::Failed
    )
}

/// Whether the agent's menu offers the choice of an engine: the agent can be switched and some
/// engine has no tab yet.
pub fn menu_offers_engines(session: &Session) -> bool {
    let shown = tabs(session);
    can_switch(session)
        && AgentKind::ALL
            .iter()
            .any(|&agent| !shown.iter().any(|tab| tab.agent == Kind::from(agent)))
}

/// What a button of the bar does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BarAction {
    /// The switch goes on now, without waiting for the turn to end.
    SwitchNow,
    /// The switch goes on although some of the conversation could not be read.
    ContinueAnyway,
    /// The switch is given up and the working engine stays.
    Cancel,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BarButton {
    pub words: String,
    pub action: BarAction,
}

/// The bar of a switch that is under way. `gaps` are the parts of the conversation that could not
/// be read, when the owner is asked about them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SwitchBar {
    pub words: String,
    pub gaps: Vec<String>,
    pub buttons: Vec<BarButton>,
}

/// The bar of the switch that is under way, if any. Only a switch that waits for the end of a
/// turn has buttons while it works; one that asks about gaps has its own two.
pub fn switch_bar(session: &Session) -> Option<SwitchBar> {
    let switching = session.switching.as_ref()?;
    let working = agent_kinds::name(agent_kinds::kind_of(session));
    let to = agent_kinds::name(Kind::from(switching.to));
    let bar = match switching.phase {
        SwitchPhase::Finishing => SwitchBar {
            words: format!("{working} is finishing its task, then {to} goes on."),
            gaps: vec![],
            buttons: vec![
                BarButton {
                    words: "Switch now".into(),
                    action: BarAction::SwitchNow,
                },
                BarButton {
                    words: format!("Stay with {working}"),
                    action: BarAction::Cancel,
                },
            ],
        },
        SwitchPhase::Asks => SwitchBar {
            words: "Not all of the conversation could be read:".into(),
            gaps: switching.gaps.clone(),
            buttons: vec![
                BarButton {
                    words: "Continue anyway".into(),
                    action: BarAction::ContinueAnyway,
                },
                BarButton {
                    words: "Cancel".into(),
                    action: BarAction::Cancel,
                },
            ],
        },
        SwitchPhase::Stopping | SwitchPhase::Reading | SwitchPhase::Starting => SwitchBar {
            words: format!("Switching to {to}\u{2026}"),
            gaps: vec![],
            buttons: vec![],
        },
    };
    Some(bar)
}

/// How long the options are not asked for again after this many failures in a row.
pub fn retry_pause(failures: u32) -> std::time::Duration {
    let doubled = 5u64.saturating_mul(1 << failures.saturating_sub(1).min(4));
    std::time::Duration::from_secs(doubled.min(60))
}
