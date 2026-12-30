use chrono::{NaiveDate, TimeZone, Utc};
use std::collections::BTreeMap;
use switchyard_proto::*;
use switchyard_store::{Store, UsageOfModel};

fn usage(input: u64, cost: f64) -> TokenUsage {
    TokenUsage {
        input_tokens: input,
        output_tokens: input * 2,
        cache_read_tokens: input * 3,
        cache_write_tokens: input * 4,
        estimated_cost_usd: cost,
        unpriced_models: Vec::new(),
    }
}

fn row(session: &str, model: &str, input: u64, cost: f64) -> UsageOfModel {
    UsageOfModel {
        session_id: session.into(),
        model: model.into(),
        agent: Some(AgentKind::Claude),
        usage: usage(input, cost),
    }
}

#[test]
fn usage_is_summed_over_days_by_agent_and_model() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().join("yard.db")).unwrap();
    let day = |d| NaiveDate::from_ymd_opt(2026, 12, d).unwrap();
    let models = |list: &[(&str, TokenUsage)]| -> BTreeMap<String, TokenUsage> {
        list.iter()
            .map(|(model, usage)| (model.to_string(), usage.clone()))
            .collect()
    };
    let total = usage(100, 100.0);
    store
        .set_usage_day(
            "s1",
            switchyard_proto::AgentKind::Claude,
            day(1),
            &total,
            &models(&[("opus", usage(1, 0.5)), ("haiku", usage(2, 0.25))]),
        )
        .unwrap();
    store
        .set_usage_day(
            "s1",
            switchyard_proto::AgentKind::Claude,
            day(2),
            &total,
            &models(&[("opus", usage(10, 1.0))]),
        )
        .unwrap();
    // A day recorded without models counts for the unknown model.
    store
        .set_usage_total(
            "s1",
            switchyard_proto::AgentKind::Claude,
            day(3),
            &usage(5, 2.0),
        )
        .unwrap();
    store
        .set_usage_day(
            "s2",
            switchyard_proto::AgentKind::Claude,
            day(1),
            &total,
            &models(&[("opus", usage(7, 0.5))]),
        )
        .unwrap();

    assert_eq!(
        store.usage_by_agent_and_model().unwrap(),
        [
            row("s1", "<unknown>", 5, 2.0),
            row("s1", "haiku", 2, 0.25),
            row("s1", "opus", 11, 1.5),
            row("s2", "opus", 7, 0.5),
        ]
    );
}

#[test]
fn a_removed_agent_still_has_its_tool() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().join("yard.db")).unwrap();
    let day = NaiveDate::from_ymd_opt(2026, 12, 1).unwrap();
    store
        .upsert_session(&session("s1", SessionState::Running))
        .unwrap();
    store
        .set_usage_total(
            "s1",
            switchyard_proto::AgentKind::Codex,
            day,
            &usage(1, 0.5),
        )
        .unwrap();
    store
        .set_usage_total(
            "s2",
            switchyard_proto::AgentKind::Claude,
            day,
            &usage(1, 0.5),
        )
        .unwrap();
    store.delete_session("s1").unwrap();

    let agents: Vec<_> = store
        .usage_by_agent_and_model()
        .unwrap()
        .into_iter()
        .map(|row| (row.session_id, row.agent))
        .collect();
    assert_eq!(
        agents,
        [
            ("s1".into(), Some(AgentKind::Codex)),
            ("s2".into(), Some(AgentKind::Claude))
        ]
    );
}

#[test]
fn a_cost_the_database_cannot_sum_is_no_number() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().join("yard.db")).unwrap();
    for (day, cost) in [(1, f64::INFINITY), (2, f64::NEG_INFINITY)] {
        let day = NaiveDate::from_ymd_opt(2026, 12, day).unwrap();
        store
            .set_usage_total(
                "s1",
                switchyard_proto::AgentKind::Claude,
                day,
                &usage(1, cost),
            )
            .unwrap();
    }
    let rows = store.usage_by_agent_and_model().unwrap();
    assert!(rows[0].usage.estimated_cost_usd.is_nan());
}

fn session(id: &str, state: SessionState) -> Session {
    Session {
        account: None,
        engines: Vec::new(),
        switching: None,
        on_limit: None,
        files: None,
        running: 0,
        id: id.into(),
        name: "s".into(),
        source_item_id: None,
        agent: AgentKind::Codex,
        host: LOCAL_HOST.into(),
        workspace_kind: WorkspaceKind::Scratch,
        path: "/tmp/x".into(),
        repo_path: None,
        branch: None,
        base_branch: None,
        graduated_to: None,
        tmux_target: "t".into(),
        state,
        waiting_reason: Some(WaitingReason::Question),
        pr_url: None,
        pull_needs_you: false,
        failure_reason: None,
        conversation_id: None,
        agent_started: false,
        remote_control: false,
        other_agents: Vec::new(),
        opened_by: None,
        earlier_conversations: Vec::new(),
        circles: None,
        circles_quiet: false,
        routine: None,
        collisions: 0,
        limit_stop: None,
        terminal: Default::default(),
        interruption: None,
        last_message: None,
        question: None,
        pinned: false,
        last_event_at: None,
        created_at: ts(),
        ended_at: None,
        progress: None,
        copy_removed_at: None,
        usage: TokenUsage::default(),
    }
}

fn ts() -> chrono::DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 1, 2, 3, 4, 5).unwrap()
}

/// Rows from before the engine was recorded, of agents that nothing named at the update.
#[test]
fn a_row_without_an_engine_takes_the_one_of_the_history() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("yard.db");
    let store = Store::open(&path).unwrap();
    let day = NaiveDate::from_ymd_opt(2026, 12, 1).unwrap();
    // `session` works with Codex.
    store
        .upsert_session(&session("known", SessionState::Running))
        .unwrap();
    let models = BTreeMap::from([("m".to_string(), usage(1, 0.5))]);
    for id in ["known", "unknown"] {
        store
            .set_usage_day(id, AgentKind::Claude, day, &usage(1, 0.5), &models)
            .unwrap();
    }
    let conn = rusqlite::Connection::open(&path).unwrap();
    for table in ["usage", "usage_models"] {
        conn.execute(&format!("UPDATE {table} SET agent = ''"), [])
            .unwrap();
    }

    let agents: Vec<_> = store
        .usage_by_agent_and_model()
        .unwrap()
        .into_iter()
        .map(|row| (row.session_id, row.model, row.agent))
        .collect();
    assert_eq!(
        agents,
        [
            ("known".into(), "m".into(), Some(AgentKind::Codex)),
            ("unknown".into(), "m".into(), None)
        ]
    );
}
