use chrono::{NaiveDate, TimeZone, Utc};
use std::collections::BTreeMap;
use std::sync::Arc;
use switchyard_proto::*;
use switchyard_store::{Store, StoreError};

fn ts() -> chrono::DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 1, 2, 3, 4, 5).unwrap()
}

fn item(external_id: &str) -> SourceItem {
    SourceItem {
        id: format!("item-{external_id}"),
        source: SourceKind::Jira,
        external_id: external_id.into(),
        url: "https://example.test/1".into(),
        title: "Title".into(),
        body: "Body".into(),
        status: "Open".into(),
        seen: false,
        dismissed: false,
        changes: vec![],
        session_id: None,
        updated_at: ts(),
    }
}

fn session(id: &str, state: SessionState) -> Session {
    Session {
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
        policy: "balanced".into(),
        overrides: BTreeMap::from([(Capability::AwsRead, RuleMode::Block)]),
        state,
        waiting_reason: Some(WaitingReason::PlanReady),
        pr_url: None,
        failure_reason: None,
        conversation_id: None,
        known_gaps: Vec::new(),
        agent_started: false,
        needs_project_consent: false,
        plan_first: false,
        plan_approved: false,
        consented_hooks: None,
        outside_policy: Vec::new(),
        unreviewable_files: Vec::new(),
        uses_lfs: false,
        created_at: ts(),
        ended_at: None,
        usage: TokenUsage::default(),
    }
}

fn approval(id: &str) -> Approval {
    Approval {
        host: None,
        id: id.into(),
        session_id: "s1".into(),
        capability: Capability::TerraformApply,
        detail: "terraform apply".into(),
        requested_at: ts(),
        decision: None,
        answered_from: None,
        note: None,
        decided_at: None,
        also: vec![],
        warning: None,
    }
}

fn usage(input: u64) -> TokenUsage {
    TokenUsage {
        input_tokens: input,
        output_tokens: 2,
        cache_read_tokens: 3,
        cache_write_tokens: 4,
        estimated_cost_usd: 0.5,
        unpriced_models: vec![],
    }
}

fn day(d: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 1, d).unwrap()
}

#[test]
fn store_is_send_and_sync() {
    fn assert_traits<T: Send + Sync>() {}
    assert_traits::<Store>();
}

#[test]
fn settings_default_until_saved_then_single_row() {
    let store = Store::open_in_memory().unwrap();
    assert!(
        store.get_settings().unwrap().is_none(),
        "store seeds nothing"
    );
    let mut settings = Settings {
        poll_interval_seconds: 30,
        ..Settings::default()
    };
    store.put_settings(&settings).unwrap();
    settings.poll_interval_seconds = 60;
    store.put_settings(&settings).unwrap();
    assert_eq!(
        store.get_settings().unwrap().unwrap().poll_interval_seconds,
        60
    );
}

#[test]
fn session_roundtrip_for_every_state_and_agent() {
    let store = Store::open_in_memory().unwrap();
    for (i, state) in SessionState::ALL.iter().enumerate() {
        let s = session(&format!("s{i}"), *state);
        store.upsert_session(&s).unwrap();
        assert_eq!(store.get_session(&s.id).unwrap(), Some(s));
    }
    assert_eq!(
        store.list_sessions().unwrap().len(),
        SessionState::ALL.len()
    );
    store.delete_session("s0").unwrap();
    assert_eq!(store.get_session("s0").unwrap(), None);
    assert!(matches!(
        store.delete_session("s0"),
        Err(StoreError::NotFound(_))
    ));
}

#[test]
fn enum_columns_use_serde_names() {
    let store = Store::open_in_memory().unwrap();
    store
        .upsert_session(&session("s1", SessionState::WaitingOnMe))
        .unwrap();
    store.upsert_source_item(&item("A-1")).unwrap();
    assert_eq!(
        store
            .raw_text("SELECT state FROM sessions WHERE id='s1'")
            .unwrap(),
        "waiting_on_me"
    );
    assert_eq!(
        store
            .raw_text("SELECT source FROM source_items LIMIT 1")
            .unwrap(),
        "jira"
    );
}

#[test]
fn other_entities_roundtrip() {
    let store = Store::open_in_memory().unwrap();
    let host = Host {
        name: "box".into(),
        ssh_target: "me@box".into(),
        daemon_version: None,
        status: HostStatus::Connected,
    };
    store.upsert_host(&host).unwrap();
    assert_eq!(store.list_hosts().unwrap(), vec![host.clone()]);
    store.delete_host("box").unwrap();
    assert!(store.get_host("box").unwrap().is_none());

    let repo = RepoConfig {
        path: "/r".into(),
        default_base_branch: "main".into(),
        default_agent: AgentKind::Claude,
        default_policy: "balanced".into(),
        worktree_root: "/w".into(),
    };
    store.upsert_repo(&repo).unwrap();
    assert_eq!(store.get_repo("/r").unwrap(), Some(repo));

    let cred = CredentialBinding {
        name: "aws-dev".into(),
        kind: CredentialKind::AwsRole,
        reference: "arn:aws:iam::1:role/x".into(),
        ttl_seconds: 900,
        visibility: CredentialVisibility::HelperOnly,
        env_var: None,
        aws_source_profile: Some("admin".into()),
        aws_region: Some("eu-west-1".into()),
    };
    store.upsert_credential(&cred).unwrap();
    assert_eq!(store.list_credentials().unwrap(), vec![cred]);

    let profile = PolicyProfile {
        name: "custom".into(),
        rules: BTreeMap::from([(
            Capability::AwsRead,
            CapabilityRule {
                mode: RuleMode::Allow,
                approvable: true,
            },
        )]),
        network_allowlist: vec![],
        protected_branches: vec!["main".into()],
        prod_aws_profiles: vec![],
        credential_bindings: vec![],
        mcp_allowlist: vec![],
        aws_regions: vec![],
    };
    store.upsert_policy_profile(&profile).unwrap();
    assert_eq!(store.get_policy_profile("custom").unwrap(), Some(profile));

    let n1 = Note {
        id: "n1".into(),
        session_id: "s1".into(),
        kind: NoteKind::Plan,
        body: "b".into(),
        exported: false,
        created_at: ts(),
    };
    let n2 = Note {
        id: "n2".into(),
        session_id: "s2".into(),
        ..n1.clone()
    };
    store.upsert_note(&n1).unwrap();
    store.upsert_note(&n2).unwrap();
    assert_eq!(store.list_notes("s1").unwrap(), vec![n1]);
    store.delete_note("n2").unwrap();
    assert!(store.get_note("n2").unwrap().is_none());
}

#[test]
fn upsert_source_item_new_item_is_stored_as_given() {
    let store = Store::open_in_memory().unwrap();
    let stored = store.upsert_source_item(&item("A-1")).unwrap();
    assert_eq!(stored, item("A-1"));
    assert_eq!(store.get_source_item("item-A-1").unwrap(), Some(stored));
}

#[test]
fn upsert_source_item_unchanged_preserves_seen_and_dismissed() {
    let store = Store::open_in_memory().unwrap();
    store.upsert_source_item(&item("A-1")).unwrap();
    store
        .set_source_item_flags("item-A-1", Some(true), Some(true))
        .unwrap();
    let mut again = item("A-1");
    again.id = "different-id".into();
    let stored = store.upsert_source_item(&again).unwrap();
    assert_eq!(stored.id, "item-A-1", "identity is (source, external_id)");
    assert!(stored.seen && stored.dismissed);
    assert!(stored.changes.is_empty());
}

#[test]
fn upsert_source_item_fills_changes_and_clears_seen() {
    let store = Store::open_in_memory().unwrap();
    store.upsert_source_item(&item("A-1")).unwrap();
    store
        .set_source_item_flags("item-A-1", Some(true), Some(true))
        .unwrap();
    let mut edited = item("A-1");
    edited.title = "New title".into();
    edited.status = "Done".into();
    let stored = store.upsert_source_item(&edited).unwrap();
    assert!(!stored.seen);
    assert!(stored.dismissed, "dismissal survives changes");
    assert_eq!(stored.title, "New title");
    assert_eq!(stored.changes.len(), 2);
    assert!(stored.changes[0].contains("title") && stored.changes[1].contains("status"));

    let mut body_edit = edited.clone();
    body_edit.body = "other".into();
    let stored = store.upsert_source_item(&body_edit).unwrap();
    assert_eq!(stored.changes.len(), 3, "changes accumulate until seen");

    let seen = store
        .set_source_item_flags("item-A-1", Some(true), None)
        .unwrap();
    assert!(seen.seen && seen.changes.is_empty());
}

#[test]
fn source_item_session_link_survives_upsert() {
    let store = Store::open_in_memory().unwrap();
    store.upsert_source_item(&item("A-1")).unwrap();
    store
        .set_source_item_session("item-A-1", Some("s1"))
        .unwrap();
    let stored = store.upsert_source_item(&item("A-1")).unwrap();
    assert_eq!(stored.session_id.as_deref(), Some("s1"));
    store.delete_source_item("item-A-1").unwrap();
    assert!(store.list_source_items().unwrap().is_empty());
}

#[test]
fn decide_approval_second_decision_conflicts() {
    let store = Store::open_in_memory().unwrap();
    store.upsert_approval(&approval("a1")).unwrap();
    assert_eq!(store.list_pending_approvals().unwrap().len(), 1);
    let decided = store
        .decide_approval(
            "a1",
            ApprovalDecision::Once,
            AnsweredFrom::App,
            Some("ok"),
            ts(),
        )
        .unwrap();
    assert_eq!(decided.decision, Some(ApprovalDecision::Once));
    assert_eq!(decided.answered_from, Some(AnsweredFrom::App));
    assert_eq!(decided.note.as_deref(), Some("ok"));
    assert!(store.list_pending_approvals().unwrap().is_empty());
    let second = store.decide_approval(
        "a1",
        ApprovalDecision::Deny,
        AnsweredFrom::Terminal,
        None,
        ts(),
    );
    assert!(matches!(second, Err(StoreError::Conflict(_))));
    assert_eq!(
        store.get_approval("a1").unwrap().unwrap().decision,
        Some(ApprovalDecision::Once)
    );
    let missing =
        store.decide_approval("zz", ApprovalDecision::Once, AnsweredFrom::App, None, ts());
    assert!(matches!(missing, Err(StoreError::NotFound(_))));
}

#[test]
fn decide_approval_has_exactly_one_winner_across_threads() {
    let store = Arc::new(Store::open_in_memory().unwrap());
    store.upsert_approval(&approval("a1")).unwrap();
    let handles: Vec<_> = (0..8)
        .map(|_| {
            let store = store.clone();
            std::thread::spawn(move || {
                store
                    .decide_approval(
                        "a1",
                        ApprovalDecision::Session,
                        AnsweredFrom::App,
                        None,
                        ts(),
                    )
                    .is_ok()
            })
        })
        .collect();
    let winners = handles
        .into_iter()
        .map(|h| h.join().unwrap())
        .filter(|ok| *ok)
        .count();
    assert_eq!(winners, 1);
}

#[test]
fn usage_totals_replace_instead_of_double_counting() {
    let store = Store::open_in_memory().unwrap();
    store.set_usage_total("s1", day(1), &usage(10)).unwrap();
    store.set_usage_total("s1", day(1), &usage(10)).unwrap();
    assert_eq!(store.usage_for_day(day(1)).unwrap().input_tokens, 10);
    store.set_usage_total("s1", day(1), &usage(25)).unwrap();
    assert_eq!(store.usage_for_day(day(1)).unwrap().input_tokens, 25);
}

#[test]
fn usage_for_day_sums_sessions_and_is_per_day() {
    let store = Store::open_in_memory().unwrap();
    store.set_usage_total("s1", day(1), &usage(10)).unwrap();
    store.set_usage_total("s2", day(1), &usage(5)).unwrap();
    store.set_usage_total("s1", day(2), &usage(7)).unwrap();
    let total = store.usage_for_day(day(1)).unwrap();
    assert_eq!(total.input_tokens, 15);
    assert_eq!(total.output_tokens, 4);
    assert!((total.estimated_cost_usd - 1.0).abs() < 1e-9);
    assert_eq!(store.usage_for_day(day(3)).unwrap(), TokenUsage::default());
    assert_eq!(store.usage_for_session("s1").unwrap().input_tokens, 17);
}

#[cfg(unix)]
#[test]
fn file_store_is_private_wal_and_persistent_across_reopen() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sub").join("yard.db");
    {
        let store = Store::open(&path).unwrap();
        store
            .upsert_session(&session("s1", SessionState::Running))
            .unwrap();
        assert_eq!(store.raw_text("PRAGMA journal_mode").unwrap(), "wal");
    }
    let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
    let store = Store::open(&path).unwrap();
    assert!(store.get_session("s1").unwrap().is_some());
    for suffix in ["-wal", "-shm"] {
        let mut p = path.clone().into_os_string();
        p.push(suffix);
        if let Ok(meta) = std::fs::metadata(&p) {
            assert_eq!(meta.permissions().mode() & 0o777, 0o600);
        }
    }
}

#[test]
fn reopening_applies_no_migration_twice_and_rejects_newer_schema() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("yard.db");
    let v = {
        let store = Store::open(&path).unwrap();
        store.schema_version().unwrap()
    };
    assert!(v >= 1);
    assert_eq!(Store::open(&path).unwrap().schema_version().unwrap(), v);
    rusqlite_set_version(&path, v + 5);
    assert!(matches!(
        Store::open(&path),
        Err(StoreError::SchemaTooNew { .. })
    ));
}

fn rusqlite_set_version(path: &std::path::Path, version: i64) {
    let conn = rusqlite::Connection::open(path).unwrap();
    conn.pragma_update(None, "user_version", version).unwrap();
}

#[test]
fn usage_by_session_for_a_day_keeps_unpriced_models() {
    let store = Store::open_in_memory().unwrap();
    let mut a = usage(10);
    a.unpriced_models = vec!["mystery-1".into()];
    let mut b = usage(5);
    b.unpriced_models = vec!["mystery-1".into(), "other".into()];
    store.set_usage_total("s1", day(1), &a).unwrap();
    store.set_usage_total("s2", day(1), &b).unwrap();
    store.set_usage_total("s1", day(2), &usage(99)).unwrap();

    let by_session = store.usage_by_session_for_day(day(1)).unwrap();
    assert_eq!(by_session.len(), 2);
    assert_eq!(by_session["s1"].input_tokens, 10);
    assert_eq!(by_session["s1"].unpriced_models, vec!["mystery-1"]);
    assert_eq!(by_session["s2"].unpriced_models, vec!["mystery-1", "other"]);

    // Totals carry the union, sorted and deduplicated.
    assert_eq!(
        store.usage_for_day(day(1)).unwrap().unpriced_models,
        vec!["mystery-1", "other"]
    );
    assert!(store
        .usage_for_day(day(2))
        .unwrap()
        .unpriced_models
        .is_empty());
    assert!(store.usage_by_session_for_day(day(9)).unwrap().is_empty());
}
