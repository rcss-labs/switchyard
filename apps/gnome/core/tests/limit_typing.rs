//! Which `terminal_type` reasons this app types, and when a wind-down must stop before its next step.

use app_core::agent_kinds::Kind;
use app_core::limits::{NotTyped, TypeReason};
use switchyard_proto::{AgentKind, SwitchPhase};

#[test]
fn only_the_reset_needs_its_mark() {
    assert!(TypeReason::LimitReset.needs_limit_mark());
    assert!(!TypeReason::WindDown.needs_limit_mark());
    assert!(!TypeReason::CheckEmpty.needs_limit_mark());
}

#[test]
fn an_unknown_reason_is_no_request() {
    assert_eq!(
        TypeReason::parse("limit_reset"),
        Some(TypeReason::LimitReset)
    );
    assert_eq!(TypeReason::parse("wind_down"), Some(TypeReason::WindDown));
    assert_eq!(
        TypeReason::parse("check_empty"),
        Some(TypeReason::CheckEmpty)
    );
    assert_eq!(TypeReason::parse("something_else"), None);
}

#[test]
fn wind_down_holds_while_the_agent_finishes() {
    let started = Kind::from(AgentKind::Claude);
    assert_eq!(
        app_core::limits::wind_down_holds(started, Some(started), None),
        Ok(())
    );
    assert_eq!(
        app_core::limits::wind_down_holds(started, Some(started), Some(SwitchPhase::Finishing)),
        Ok(())
    );
}

#[test]
fn wind_down_fails_when_the_engine_changes() {
    let started = Kind::from(AgentKind::Claude);
    let other = Kind::from(AgentKind::Codex);
    assert_eq!(
        app_core::limits::wind_down_holds(started, Some(other), None),
        Err(NotTyped::Failed)
    );
    assert_eq!(
        app_core::limits::wind_down_holds(started, None, None),
        Err(NotTyped::Failed),
        "a session that is gone"
    );
}

#[test]
fn wind_down_fails_while_the_switch_is_moving() {
    let started = Kind::from(AgentKind::Claude);
    for phase in [
        SwitchPhase::Stopping,
        SwitchPhase::Reading,
        SwitchPhase::Starting,
    ] {
        assert_eq!(
            app_core::limits::wind_down_holds(started, Some(started), Some(phase)),
            Err(NotTyped::Failed),
            "{phase:?}"
        );
    }
}

/// Before its first step a wind-down needs a switch that waits for the end of the turn.
#[test]
fn a_wind_down_starts_only_while_the_switch_waits() {
    assert_eq!(
        app_core::limits::wind_down_starts(Some(SwitchPhase::Finishing)),
        Ok(())
    );
    for phase in [
        None,
        Some(SwitchPhase::Asks),
        Some(SwitchPhase::Stopping),
        Some(SwitchPhase::Reading),
        Some(SwitchPhase::Starting),
    ] {
        assert_eq!(
            app_core::limits::wind_down_starts(phase),
            Err(NotTyped::Failed),
            "{phase:?}"
        );
    }
}
