//! Switching at a limit: the order of the engines an agent goes on with, and which one that is.

use super::*;
use chrono::{DateTime, Utc};
use switchyard_proto::{AgentKind, EngineChoice, OnLimit, Session};

/// The refusal of a process of an agent that tries to set the engine of an agent.
pub(super) const OWNER_CHOOSES_ENGINE: &str =
    "Only the owner chooses which engine an agent goes on with.";

/// What a switch knows of one engine: whether it can start here, whether it is signed out, and
/// when its limit is over (none while it has room).
pub(super) struct Candidate {
    pub agent: AgentKind,
    pub can_start: bool,
    pub signed_out: bool,
    pub spent_until: Option<DateTime<Utc>>,
}

/// The order with each engine once, the first entry of an engine kept, and each engine it does
/// not name added at the end, unticked.
pub(super) fn tidied(on_limit: OnLimit) -> OnLimit {
    let mut order: Vec<EngineChoice> = Vec::new();
    for choice in on_limit.order {
        if !order.iter().any(|kept| kept.agent == choice.agent) {
            order.push(choice);
        }
    }
    for &agent in AgentKind::ALL {
        if !order.iter().any(|kept| kept.agent == agent) {
            order.push(EngineChoice { agent, used: false });
        }
    }
    OnLimit {
        on: on_limit.on,
        order,
    }
}

/// The engines that are ticked, in the order.
#[allow(dead_code)]
fn ticked(order: &OnLimit) -> impl Iterator<Item = AgentKind> + '_ {
    order
        .order
        .iter()
        .filter(|choice| choice.used)
        .map(|choice| choice.agent)
}

/// Can the engine start now: it is not signed out, and its limit is over or was never seen.
#[allow(dead_code)]
fn is_free(agent: AgentKind, all: &[Candidate], now: DateTime<Utc>) -> bool {
    all.iter().any(|candidate| {
        candidate.agent == agent
            && candidate.can_start
            && !candidate.signed_out
            && candidate.spent_until.is_none_or(|until| until <= now)
    })
}

/// The engine that goes on at a limit of `working`: the first ticked one after it in the order
/// that is free. None when switching at a limit is off.
#[allow(dead_code)]
pub(super) fn next(
    order: &OnLimit,
    working: AgentKind,
    all: &[Candidate],
    now: DateTime<Utc>,
) -> Option<AgentKind> {
    if !order.on {
        return None;
    }
    ticked(order)
        .filter(|&agent| agent != working)
        .find(|&agent| is_free(agent, all, now))
}

/// The first ticked engine higher in the order than `working` that is free: the one an agent
/// goes back to. None when switching at a limit is off.
#[allow(dead_code)]
pub(super) fn preferred(
    order: &OnLimit,
    working: AgentKind,
    all: &[Candidate],
    now: DateTime<Utc>,
) -> Option<AgentKind> {
    if !order.on {
        return None;
    }
    let position = order
        .order
        .iter()
        .position(|choice| choice.agent == working)?;
    order.order[..position]
        .iter()
        .filter(|choice| choice.used)
        .map(|choice| choice.agent)
        .find(|&agent| is_free(agent, all, now))
}

/// The ticked engine whose limit is over earliest, with that time. It can start and is not
/// signed out; an engine without a known time is not named.
#[allow(dead_code)]
pub(super) fn first_free(order: &OnLimit, all: &[Candidate]) -> Option<(AgentKind, DateTime<Utc>)> {
    ticked(order)
        .filter_map(|agent| {
            let candidate = all.iter().find(|candidate| candidate.agent == agent)?;
            if !candidate.can_start || candidate.signed_out {
                return None;
            }
            candidate.spent_until.map(|until| (agent, until))
        })
        .min_by_key(|&(_, until)| until)
}

/// An agent's own order when it has one, else the order of Settings.
#[allow(dead_code)]
pub(super) fn order_for(own: Option<&OnLimit>, settings: &OnLimit) -> OnLimit {
    own.unwrap_or(settings).clone()
}

impl Engine {
    /// The order that applies to this session.
    #[allow(dead_code)]
    pub(super) fn on_limit_of(&self, session: &Session) -> OnLimit {
        order_for(session.on_limit.as_ref(), &self.settings().on_limit)
    }

    /// `sessions.on_limit`: the owner's order for this agent, or back to Settings without one.
    pub(super) fn sessions_on_limit(&self, call: switchyard_proto::SetOnLimit) -> ApiResult {
        self.not_an_agent(&call.id, OWNER_CHOOSES_ENGINE)?;
        let own = call.on_limit.map(tidied);
        let session = self.update_session(&call.id, |stored| {
            let changes = stored.on_limit != own;
            stored.on_limit = own;
            changes
        })?;
        to_value(&self.shown(session))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn now() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 28, 12, 0, 0).unwrap()
    }

    fn choice(agent: AgentKind, used: bool) -> EngineChoice {
        EngineChoice { agent, used }
    }

    fn order(on: bool, choices: &[(AgentKind, bool)]) -> OnLimit {
        OnLimit {
            on,
            order: choices
                .iter()
                .map(|&(agent, used)| choice(agent, used))
                .collect(),
        }
    }

    fn free(agent: AgentKind) -> Candidate {
        Candidate {
            agent,
            can_start: true,
            signed_out: false,
            spent_until: None,
        }
    }

    fn spent(agent: AgentKind, until: DateTime<Utc>) -> Candidate {
        Candidate {
            spent_until: Some(until),
            ..free(agent)
        }
    }

    #[test]
    fn the_order_decides() {
        let all = [
            free(AgentKind::Claude),
            free(AgentKind::Codex),
            free(AgentKind::Opencode),
        ];
        let codex_first = order(
            true,
            &[
                (AgentKind::Codex, true),
                (AgentKind::Claude, true),
                (AgentKind::Opencode, true),
            ],
        );
        assert_eq!(
            next(&codex_first, AgentKind::Opencode, &all, now()),
            Some(AgentKind::Codex)
        );
        let claude_first = order(
            true,
            &[
                (AgentKind::Claude, true),
                (AgentKind::Codex, true),
                (AgentKind::Opencode, true),
            ],
        );
        assert_eq!(
            next(&claude_first, AgentKind::Opencode, &all, now()),
            Some(AgentKind::Claude)
        );
    }

    #[test]
    fn an_engine_at_its_limit_is_passed_over() {
        let working = AgentKind::Opencode;
        let line = order(
            true,
            &[
                (AgentKind::Claude, true),
                (AgentKind::Codex, true),
                (AgentKind::Opencode, true),
            ],
        );
        let claude_spent = [
            spent(AgentKind::Claude, now() + chrono::Duration::hours(1)),
            free(AgentKind::Codex),
            free(AgentKind::Opencode),
        ];
        assert_eq!(
            next(&line, working, &claude_spent, now()),
            Some(AgentKind::Codex)
        );
        let reset_passed = [
            spent(AgentKind::Claude, now()),
            free(AgentKind::Codex),
            free(AgentKind::Opencode),
        ];
        assert_eq!(
            next(&line, working, &reset_passed, now()),
            Some(AgentKind::Claude)
        );
    }

    #[test]
    fn unticked_missing_and_signed_out_are_passed_over() {
        let unticked = order(
            true,
            &[
                (AgentKind::Claude, false),
                (AgentKind::Codex, true),
                (AgentKind::Opencode, true),
            ],
        );
        let all = [
            free(AgentKind::Claude),
            free(AgentKind::Codex),
            free(AgentKind::Opencode),
        ];
        assert_eq!(
            next(&unticked, AgentKind::Opencode, &all, now()),
            Some(AgentKind::Codex)
        );

        let missing = order(true, &[(AgentKind::Codex, true)]);
        let codex_cannot_start = [
            Candidate {
                can_start: false,
                ..free(AgentKind::Codex)
            },
            free(AgentKind::Claude),
            free(AgentKind::Opencode),
        ];
        assert_eq!(
            next(&missing, AgentKind::Claude, &codex_cannot_start, now()),
            None
        );

        let signed_out = [
            free(AgentKind::Claude),
            Candidate {
                signed_out: true,
                ..free(AgentKind::Codex)
            },
            free(AgentKind::Opencode),
        ];
        assert_eq!(
            next(&unticked, AgentKind::Opencode, &signed_out, now()),
            None
        );
    }

    #[test]
    fn all_spent_is_none_and_the_first_free_is_named() {
        let line = order(
            true,
            &[
                (AgentKind::Claude, false),
                (AgentKind::Codex, true),
                (AgentKind::Opencode, true),
            ],
        );
        let later = now() + chrono::Duration::hours(2);
        let all = [
            spent(AgentKind::Claude, now() + chrono::Duration::hours(1)),
            spent(AgentKind::Codex, later),
            free(AgentKind::Opencode),
        ];
        let working = AgentKind::Opencode;
        let all_spent = [
            spent(AgentKind::Claude, now() + chrono::Duration::hours(1)),
            spent(AgentKind::Codex, later),
            spent(AgentKind::Opencode, now() + chrono::Duration::hours(3)),
        ];
        assert_eq!(next(&line, working, &all_spent, now()), None);
        assert_eq!(first_free(&line, &all), Some((AgentKind::Codex, later)));
        assert_eq!(first_free(&order(true, &[]), &all), None);
    }

    #[test]
    fn off_is_none() {
        let off = order(
            false,
            &[
                (AgentKind::Claude, true),
                (AgentKind::Codex, true),
                (AgentKind::Opencode, true),
            ],
        );
        let all = [
            free(AgentKind::Claude),
            free(AgentKind::Codex),
            free(AgentKind::Opencode),
        ];
        assert_eq!(next(&off, AgentKind::Opencode, &all, now()), None);
        assert_eq!(preferred(&off, AgentKind::Opencode, &all, now()), None);
    }

    #[test]
    fn preferred_is_only_a_higher_one() {
        let line = order(
            true,
            &[
                (AgentKind::Claude, true),
                (AgentKind::Codex, true),
                (AgentKind::Opencode, true),
            ],
        );
        let all = [
            free(AgentKind::Claude),
            free(AgentKind::Codex),
            free(AgentKind::Opencode),
        ];
        assert_eq!(
            preferred(&line, AgentKind::Codex, &all, now()),
            Some(AgentKind::Claude)
        );
        assert_eq!(preferred(&line, AgentKind::Claude, &all, now()), None);

        let claude_spent = [
            spent(AgentKind::Claude, now() + chrono::Duration::hours(1)),
            free(AgentKind::Codex),
            free(AgentKind::Opencode),
        ];
        assert_eq!(
            preferred(&line, AgentKind::Codex, &claude_spent, now()),
            None
        );
    }

    #[test]
    fn an_order_without_an_engine_gets_it_at_the_end_unticked() {
        let missing = tidied(order(true, &[(AgentKind::Codex, true)]));
        assert_eq!(
            missing.order,
            vec![
                choice(AgentKind::Codex, true),
                choice(AgentKind::Claude, false),
                choice(AgentKind::Opencode, false),
            ]
        );
        assert!(missing.on);

        let twice = tidied(order(
            false,
            &[
                (AgentKind::Codex, true),
                (AgentKind::Codex, false),
                (AgentKind::Claude, true),
            ],
        ));
        assert_eq!(
            twice.order,
            vec![
                choice(AgentKind::Codex, true),
                choice(AgentKind::Claude, true),
                choice(AgentKind::Opencode, false),
            ]
        );
    }

    #[test]
    fn an_agent_without_its_own_follows_settings() {
        let settings = order(
            true,
            &[(AgentKind::Codex, true), (AgentKind::Claude, false)],
        );
        let own = order(false, &[(AgentKind::Opencode, true)]);
        assert_eq!(order_for(None, &settings), settings);
        assert_eq!(order_for(Some(&own), &settings), own);
    }
}
