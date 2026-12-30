use chrono::{NaiveDate, TimeZone, Utc};
use std::collections::BTreeMap;
use switchyard_proto::*;
use switchyard_store::{Store, StoreError, StoredAnomaly};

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
        detail: None,
        updated_at: ts(),
    }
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
        update_command: None,
        claude_path: None,
        codex_path: None,
        opencode_path: None,
    };
    store.upsert_host(&host).unwrap();
    assert_eq!(store.list_hosts().unwrap(), vec![host.clone()]);
    store.delete_host("box").unwrap();
    assert!(store.get_host("box").unwrap().is_none());

    let repo = RepoConfig {
        path: "/r".into(),
        default_base_branch: "main".into(),
        default_agent: AgentKind::Claude,
        worktree_root: "/w".into(),
    };
    store.upsert_repo(&repo).unwrap();
    assert_eq!(store.get_repo("/r").unwrap(), Some(repo));

    let cred = CredentialBinding {
        name: "aws-dev".into(),
        kind: CredentialKind::AwsRole,
        reference: "arn:aws:iam::1:role/x".into(),
        ttl_seconds: 900,
        env_var: None,
        aws_source_profile: Some("admin".into()),
        aws_region: Some("eu-west-1".into()),
    };
    store.upsert_credential(&cred).unwrap();
    assert_eq!(store.list_credentials().unwrap(), vec![cred]);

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

fn polled(status: &str) -> ItemDetail {
    ItemDetail {
        type_label: "Task".into(),
        chips: vec![ItemChip {
            text: status.into(),
            tone: Tone::Info,
        }],
        ..Default::default()
    }
}

fn read_whole(status: &str) -> ItemDetail {
    ItemDetail {
        facts: vec![ItemFact {
            label: "Assignee".into(),
            text: "Dana".into(),
        }],
        fetched_at: Some(ts()),
        ..polled(status)
    }
}

#[test]
fn a_poll_keeps_what_was_read_whole() {
    let store = Store::open_in_memory().unwrap();
    let mut first = item("A-1");
    first.detail = Some(read_whole("Open"));
    store.upsert_source_item(&first).unwrap();

    let mut poll = item("A-1");
    poll.detail = Some(polled("Open, as the poll says it"));
    let stored = store.upsert_source_item(&poll).unwrap();
    assert_eq!(stored.detail, Some(read_whole("Open")));
    poll.detail = None;
    let stored = store.upsert_source_item(&poll).unwrap();
    assert_eq!(stored.detail, Some(read_whole("Open")));

    // A change brings its own type and chips; the rest stays until the item is read again.
    poll.status = "Done".into();
    poll.detail = Some(polled("Done"));
    let stored = store.upsert_source_item(&poll).unwrap();
    let detail = stored.detail.unwrap();
    assert_eq!(detail.chips, polled("Done").chips);
    assert_eq!(detail.facts, read_whole("Open").facts);
    assert_eq!(detail.fetched_at, Some(ts()));
}

#[test]
fn a_poll_keeps_the_review_decision_only_of_an_untouched_pull_request() {
    let store = Store::open_in_memory().unwrap();
    let chips = |texts: &[&str]| ItemDetail {
        chips: texts
            .iter()
            .map(|text| ItemChip {
                text: (*text).into(),
                tone: Tone::Neutral,
            })
            .collect(),
        ..polled("review requested")
    };
    let texts = |item: &SourceItem| {
        let chips = item.detail.iter().flat_map(|d| &d.chips);
        chips.map(|c| c.text.clone()).collect::<Vec<_>>()
    };
    let later = ts() + chrono::Duration::hours(1);
    for (source, id, updated_at, kept) in [
        (SourceKind::Github, "A-1", ts(), &["Open", "Approved"][..]),
        // Touched at the source: what the reviews say now is not known until the next read.
        (SourceKind::Github, "A-2", later, &["Open"][..]),
        // A status of a ticket may have any name.
        (SourceKind::Jira, "A-3", ts(), &["Open"][..]),
    ] {
        let mut first = item(id);
        first.source = source;
        first.detail = Some(ItemDetail {
            fetched_at: Some(ts()),
            ..chips(&[
                "Checks failing",
                "Approved",
                "Merged",
                "Closed",
                "old label",
            ])
        });
        store.upsert_source_item(&first).unwrap();
        // A poll returns only what is open.
        let mut poll = first.clone();
        poll.status = "assigned".into();
        poll.updated_at = updated_at;
        poll.detail = Some(chips(&["Open"]));
        let stored = store.upsert_source_item(&poll).unwrap();
        assert_eq!(texts(&stored), kept, "{id}");
    }
}

#[test]
fn rewording_by_the_upgrade_is_no_change_but_a_real_edit_is() {
    let store = Store::open_in_memory().unwrap();
    for (id, body) in [("A-1", "Why\n- one"), ("A-2", "Why\n- one"), ("A-3", "Why")] {
        let mut old = item(id);
        old.body = body.into();
        store.upsert_source_item(&old).unwrap();
        store
            .set_source_item_flags(&old.id, Some(true), None)
            .unwrap();
    }
    let later = ts() + chrono::Duration::hours(1);
    let upgraded = |id: &str, body: &str, updated_at| {
        let mut new = item(id);
        new.body = body.into();
        new.detail = Some(polled("Open"));
        new.updated_at = updated_at;
        new
    };
    // Untouched at the source: even a new wording of the title is not a change.
    let mut same = upgraded("A-1", "## Why\n\n- **one**", ts());
    same.title = "Reworded".into();
    let stored = store.upsert_source_item(&same).unwrap();
    assert!(stored.seen && stored.changes.is_empty(), "{stored:?}");
    // Touched at the source, but the words are the same: a comment, say.
    let stored = store
        .upsert_source_item(&upgraded("A-2", "## Why\n\n- **one**", later))
        .unwrap();
    assert!(stored.seen && stored.changes.is_empty(), "{stored:?}");
    let stored = store
        .upsert_source_item(&upgraded("A-3", "Why not", later))
        .unwrap();
    assert!(!stored.seen);
    assert_eq!(stored.changes, ["body changed"]);
    // After the upgrade, a change of the text counts as before.
    let stored = store
        .upsert_source_item(&upgraded("A-1", "## Why\n\n- one", ts()))
        .unwrap();
    assert!(!stored.seen);
}

#[test]
fn reading_an_item_whole_is_no_change_and_keeps_the_owners_flags() {
    let store = Store::open_in_memory().unwrap();
    store.upsert_source_item(&item("A-1")).unwrap();
    store
        .set_source_item_flags("item-A-1", Some(true), Some(true))
        .unwrap();
    store
        .set_source_item_session("item-A-1", Some("s1"))
        .unwrap();
    let mut read = item("A-1");
    read.title = "Newer title".into();
    read.body = "Newer body".into();
    read.detail = Some(read_whole("Open"));
    let stored = store.set_source_item_read(&read).unwrap();
    assert_eq!(stored.title, "Newer title");
    assert_eq!(stored.body, "Newer body");
    assert_eq!(stored.detail, Some(read_whole("Open")));
    assert!(stored.seen && stored.dismissed && stored.changes.is_empty());
    assert_eq!(stored.session_id.as_deref(), Some("s1"));
    assert_eq!(store.get_source_item("item-A-1").unwrap(), Some(stored));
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
fn usage_totals_replace_instead_of_double_counting() {
    let store = Store::open_in_memory().unwrap();
    store
        .set_usage_total(
            "s1",
            switchyard_proto::AgentKind::Claude,
            day(1),
            &usage(10),
        )
        .unwrap();
    store
        .set_usage_total(
            "s1",
            switchyard_proto::AgentKind::Claude,
            day(1),
            &usage(10),
        )
        .unwrap();
    assert_eq!(store.usage_for_day(day(1)).unwrap().input_tokens, 10);
    store
        .set_usage_total(
            "s1",
            switchyard_proto::AgentKind::Claude,
            day(1),
            &usage(25),
        )
        .unwrap();
    assert_eq!(store.usage_for_day(day(1)).unwrap().input_tokens, 25);
}

#[test]
fn usage_for_day_sums_sessions_and_is_per_day() {
    let store = Store::open_in_memory().unwrap();
    store
        .set_usage_total(
            "s1",
            switchyard_proto::AgentKind::Claude,
            day(1),
            &usage(10),
        )
        .unwrap();
    store
        .set_usage_total("s2", switchyard_proto::AgentKind::Claude, day(1), &usage(5))
        .unwrap();
    store
        .set_usage_total("s1", switchyard_proto::AgentKind::Claude, day(2), &usage(7))
        .unwrap();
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
    store
        .set_usage_total("s1", switchyard_proto::AgentKind::Claude, day(1), &a)
        .unwrap();
    store
        .set_usage_total("s2", switchyard_proto::AgentKind::Claude, day(1), &b)
        .unwrap();
    store
        .set_usage_total(
            "s1",
            switchyard_proto::AgentKind::Claude,
            day(2),
            &usage(99),
        )
        .unwrap();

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

// ---- usage history ----

fn at(day: u32, h: u32, m: u32) -> chrono::DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 1, day, h, m, 0).unwrap()
}

fn model_usage(input: u64) -> TokenUsage {
    TokenUsage {
        input_tokens: input,
        ..usage(input)
    }
}

fn by_model(list: &[(&str, u64)]) -> BTreeMap<String, TokenUsage> {
    list.iter()
        .map(|(m, n)| (m.to_string(), model_usage(*n)))
        .collect()
}

/// The history for whole UTC days.
fn history(
    store: &Store,
    from: NaiveDate,
    to: NaiveDate,
    now: chrono::DateTime<Utc>,
) -> UsageHistory {
    let midnight = |d: NaiveDate| d.and_hms_opt(0, 0, 0).unwrap().and_utc();
    store
        .usage_history(
            from,
            to,
            (midnight(from), midnight(to.succ_opt().unwrap())),
            now,
        )
        .unwrap()
}

fn entry_summary(
    store: &Store,
    from: u32,
    to: u32,
    now: chrono::DateTime<Utc>,
) -> Vec<(String, u32, Option<String>, u64)> {
    history(store, day(from), day(to), now)
        .entries
        .iter()
        .map(|e| {
            (
                e.session_id.clone(),
                chrono::Datelike::day(&e.day),
                e.model.clone(),
                e.usage.input_tokens,
            )
        })
        .collect()
}

const V1: &str = "CREATE TABLE settings (id INTEGER PRIMARY KEY CHECK (id = 1), data TEXT NOT NULL);
     CREATE TABLE source_items (
        id TEXT PRIMARY KEY, source TEXT NOT NULL, external_id TEXT NOT NULL,
        updated_at TEXT NOT NULL, data TEXT NOT NULL, UNIQUE (source, external_id));
     CREATE TABLE sessions (
        id TEXT PRIMARY KEY, state TEXT NOT NULL, agent TEXT NOT NULL,
        source_item_id TEXT, created_at TEXT NOT NULL, data TEXT NOT NULL);
     CREATE INDEX sessions_state ON sessions (state);
     CREATE TABLE policy_profiles (name TEXT PRIMARY KEY, data TEXT NOT NULL);
     CREATE TABLE credentials (name TEXT PRIMARY KEY, data TEXT NOT NULL);
     CREATE TABLE hosts (name TEXT PRIMARY KEY, data TEXT NOT NULL);
     CREATE TABLE repos (path TEXT PRIMARY KEY, data TEXT NOT NULL);
     CREATE TABLE notes (
        id TEXT PRIMARY KEY, session_id TEXT NOT NULL, created_at TEXT NOT NULL, data TEXT NOT NULL);
     CREATE INDEX notes_session ON notes (session_id);
     CREATE TABLE approvals (
        id TEXT PRIMARY KEY, session_id TEXT NOT NULL, decision TEXT,
        requested_at TEXT NOT NULL, data TEXT NOT NULL);
     CREATE INDEX approvals_session ON approvals (session_id);
     CREATE TABLE usage (
        session_id TEXT NOT NULL, day TEXT NOT NULL,
        input_tokens INTEGER NOT NULL, output_tokens INTEGER NOT NULL,
        cache_read_tokens INTEGER NOT NULL, cache_write_tokens INTEGER NOT NULL,
        estimated_cost_usd REAL NOT NULL,
        PRIMARY KEY (session_id, day));
     ALTER TABLE usage ADD COLUMN unpriced_models TEXT NOT NULL DEFAULT '[]';";

#[test]
fn a_version_2_database_with_data_migrates_and_its_days_have_no_model() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("yard.db");
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch(V1).unwrap();
        for (id, state) in [
            ("old-running", SessionState::Running),
            ("old-done", SessionState::Done),
        ] {
            let s = session(id, state);
            conn.execute(
                "INSERT INTO sessions (id, state, agent, source_item_id, created_at, data)
                 VALUES (?1, ?2, 'codex', NULL, '2026-01-02T03:04:05.000000Z', ?3)",
                rusqlite::params![
                    id,
                    serde_json::to_value(state).unwrap().as_str().unwrap(),
                    serde_json::to_string(&s).unwrap()
                ],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO usage VALUES (?1, '2026-01-02', 10, 2, 3, 4, 0.5, '[]')",
                [id],
            )
            .unwrap();
        }
        conn.pragma_update(None, "user_version", 2).unwrap();
    }
    let store = Store::open(&path).unwrap();
    assert!(store.schema_version().unwrap() >= 3);
    // Totals are as they were.
    assert_eq!(store.usage_for_day(day(2)).unwrap().input_tokens, 20);
    let history = history(&store, day(1), day(3), at(3, 12, 0));
    assert_eq!(history.entries.len(), 2);
    assert!(history.entries.iter().all(|e| e.model.is_none()));
    // The open session starts its record when the database is first opened; the finished one has none.
    let times = |id: &str| {
        history
            .sessions
            .iter()
            .find(|s| s.id == id)
            .map(|s| (s.worked_seconds, s.waited_seconds))
            .unwrap()
    };
    assert_eq!(times("old-done"), (None, None));
    assert!(times("old-running").0.is_some());
    assert!(history.times_since.is_some());
    // Names survive for history.
    assert!(history
        .sessions
        .iter()
        .all(|s| s.name.as_deref() == Some("s")));
    assert!(!store.get_session("old-done").unwrap().unwrap().pinned);
}

#[test]
fn usage_of_a_session_deleted_before_the_upgrade_still_has_a_session_in_the_history() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("yard.db");
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch(V1).unwrap();
        // No row in `sessions`: the session was deleted by the version that kept no history.
        for (id, d) in [("gone", "2026-01-03"), ("gone", "2026-01-02")] {
            conn.execute(
                "INSERT INTO usage VALUES (?1, ?2, 10, 2, 3, 4, 0.5, '[]')",
                [id, d],
            )
            .unwrap();
        }
        conn.pragma_update(None, "user_version", 2).unwrap();
    }
    let store = Store::open(&path).unwrap();
    let history = history(&store, day(1), day(4), at(4, 12, 0));
    assert_eq!(history.entries.len(), 2);
    let listed: Vec<_> = history.sessions.iter().filter(|s| s.id == "gone").collect();
    assert_eq!(listed.len(), 1);
    let gone = listed[0];
    // What is not known is not made up: no name, no tool, no start.
    assert_eq!(
        (gone.name.as_deref(), gone.agent, gone.created_at),
        (None, None, None)
    );
    assert_eq!(
        (gone.state, gone.repo.as_deref(), gone.ended_at),
        (None, None, None)
    );
    assert_eq!((gone.worked_seconds, gone.waited_seconds), (None, None));
    assert!(!gone.pull_request);
}

#[test]
fn the_agent_of_a_session_deleted_before_the_upgrade_is_told_from_its_models() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("yard.db");
    {
        let store = Store::open(&path).unwrap();
        let models = by_model(&[("gpt-5.1", 10)]);
        store
            .set_usage_day(
                "gone",
                switchyard_proto::AgentKind::Claude,
                day(2),
                &model_usage(10),
                &models,
            )
            .unwrap();
    }
    let store = Store::open(&path).unwrap();
    let history = history(&store, day(1), day(3), at(3, 12, 0));
    let gone = history.sessions.iter().find(|s| s.id == "gone").unwrap();
    assert_eq!(gone.agent, Some(AgentKind::Codex));
}

#[test]
fn replacing_a_day_with_models_leaves_only_model_entries_and_drops_vanished_models() {
    let store = Store::open_in_memory().unwrap();
    store
        .upsert_session(&session("s1", SessionState::Running))
        .unwrap();
    // Recorded before models were kept.
    store
        .set_usage_total(
            "s1",
            switchyard_proto::AgentKind::Claude,
            day(2),
            &usage(30),
        )
        .unwrap();
    assert_eq!(
        entry_summary(&store, 1, 3, at(3, 0, 0)),
        [("s1".into(), 2, None, 30)]
    );

    let total = |m: &BTreeMap<String, TokenUsage>| {
        let mut t = TokenUsage::default();
        for u in m.values() {
            t.input_tokens += u.input_tokens;
            t.output_tokens += u.output_tokens;
            t.cache_read_tokens += u.cache_read_tokens;
            t.cache_write_tokens += u.cache_write_tokens;
            t.estimated_cost_usd += u.estimated_cost_usd;
        }
        t
    };
    let first = by_model(&[("a", 10), ("b", 20)]);
    store
        .set_usage_day(
            "s1",
            switchyard_proto::AgentKind::Claude,
            day(2),
            &total(&first),
            &first,
        )
        .unwrap();
    assert_eq!(
        entry_summary(&store, 1, 3, at(3, 0, 0)),
        [
            ("s1".into(), 2, Some("a".into()), 10),
            ("s1".into(), 2, Some("b".into()), 20)
        ]
    );
    // The same figures again change nothing; a model that is gone is removed.
    store
        .set_usage_day(
            "s1",
            switchyard_proto::AgentKind::Claude,
            day(2),
            &total(&first),
            &first,
        )
        .unwrap();
    let second = by_model(&[("a", 15)]);
    store
        .set_usage_day(
            "s1",
            switchyard_proto::AgentKind::Claude,
            day(2),
            &total(&second),
            &second,
        )
        .unwrap();
    assert_eq!(
        entry_summary(&store, 1, 3, at(3, 0, 0)),
        [("s1".into(), 2, Some("a".into()), 15)]
    );
    // Totals used by usage.summary follow the same replacement, and equal the sum over models.
    assert_eq!(store.usage_for_day(day(2)).unwrap().input_tokens, 15);
    // Another day of the same session is replaced on its own.
    store
        .set_usage_total("s1", switchyard_proto::AgentKind::Claude, day(1), &usage(7))
        .unwrap();
    assert_eq!(entry_summary(&store, 1, 3, at(3, 0, 0)).len(), 2);
}

#[test]
fn history_covers_only_the_days_asked_for_and_skips_empty_days() {
    let store = Store::open_in_memory().unwrap();
    store
        .upsert_session(&session("s1", SessionState::Done))
        .unwrap();
    for d in 1..=5 {
        store
            .set_usage_total(
                "s1",
                switchyard_proto::AgentKind::Claude,
                day(d),
                &usage(d as u64),
            )
            .unwrap();
    }
    store
        .set_usage_total(
            "s1",
            switchyard_proto::AgentKind::Claude,
            day(6),
            &TokenUsage::default(),
        )
        .unwrap();
    let got = entry_summary(&store, 2, 4, at(6, 0, 0));
    assert_eq!(got.iter().map(|e| e.1).collect::<Vec<_>>(), [2, 3, 4]);
    assert!(entry_summary(&store, 6, 6, at(6, 0, 0)).is_empty());
}

#[test]
fn worked_and_waited_are_clipped_to_the_period_and_an_open_interval_runs_to_now() {
    let store = Store::open_in_memory().unwrap();
    // Day 1 22:00 preparing, 23:00 running, day 2 01:00 waiting, 03:00 running (still).
    let mut s = session("s1", SessionState::Preparing);
    s.created_at = at(1, 22, 0);
    store.upsert_session_at(&s, at(1, 22, 0)).unwrap();
    for (state, when) in [
        (SessionState::Running, at(1, 23, 0)),
        (SessionState::WaitingOnMe, at(2, 1, 0)),
        (SessionState::Running, at(2, 3, 0)),
    ] {
        s.state = state;
        store.upsert_session_at(&s, when).unwrap();
    }
    // A write that changes nothing about the state records nothing.
    store.upsert_session_at(&s, at(2, 3, 30)).unwrap();
    let now = at(2, 5, 0);
    let both = history(&store, day(1), day(2), now).sessions;
    assert_eq!(
        (both[0].worked_seconds, both[0].waited_seconds),
        (Some(3600 + 2 * 3600 + 2 * 3600), Some(2 * 3600))
    );
    // Only day 2: the interval that began on day 1 counts from midnight, the open one to now.
    let second = history(&store, day(2), day(2), now).sessions;
    assert_eq!(
        (second[0].worked_seconds, second[0].waited_seconds),
        (Some(3600 + 2 * 3600), Some(2 * 3600))
    );
    // Only day 1: nothing after the end of the day, although the session went on.
    let first = history(&store, day(1), day(1), now).sessions;
    assert_eq!(
        (first[0].worked_seconds, first[0].waited_seconds),
        (Some(3600 + 3600), Some(0))
    );
    // A period the session was not active in does not list it.
    assert!(history(&store, day(1), day(1), at(1, 21, 0))
        .sessions
        .is_empty());
}

#[test]
fn time_while_core_was_stopped_is_not_counted() {
    let store = Store::open_in_memory().unwrap();
    let s = session("s1", SessionState::Running);
    store.upsert_session_at(&s, at(2, 8, 0)).unwrap();
    store
        .note_core_alive(at(2, 8, 0), chrono::Duration::seconds(150))
        .unwrap();
    store
        .note_core_alive(at(2, 8, 1), chrono::Duration::seconds(150))
        .unwrap();
    // Core is not running for two hours, then comes back.
    store
        .note_core_alive(at(2, 10, 1), chrono::Duration::seconds(150))
        .unwrap();
    store
        .note_core_alive(at(2, 10, 2), chrono::Duration::seconds(150))
        .unwrap();
    let got = history(&store, day(2), day(2), at(2, 12, 0)).sessions;
    // 08:00 to 12:00 minus the silence from 08:01 to 10:01.
    assert_eq!(got[0].worked_seconds, Some(2 * 3600));
}

#[test]
fn a_discarded_session_keeps_usage_and_only_name_agent_and_repository() {
    let store = Store::open_in_memory().unwrap();
    let mut s = session("s1", SessionState::Done);
    s.name = "Move dev Mongo".into();
    s.workspace_kind = WorkspaceKind::Worktree;
    s.repo_path = Some("/home/someone/work/infra".into());
    s.path = "/home/someone/work/infra-worktrees/s1".into();
    s.branch = Some("secret-branch-name".into());
    s.ended_at = Some(at(2, 9, 0));
    store.upsert_session_at(&s, at(2, 9, 0)).unwrap();
    store
        .set_usage_total("s1", switchyard_proto::AgentKind::Claude, day(2), &usage(5))
        .unwrap();
    store.delete_session("s1").unwrap();

    let history = history(&store, day(2), day(2), at(2, 12, 0));
    assert_eq!(history.entries.len(), 1);
    let kept = &history.sessions[0];
    assert_eq!(
        (
            kept.name.as_deref(),
            kept.agent,
            kept.repo.as_deref(),
            kept.state
        ),
        (
            Some("Move dev Mongo"),
            Some(AgentKind::Codex),
            Some("infra"),
            None
        )
    );
    assert_eq!(kept.ended_at, Some(at(2, 9, 0)));
    // Nothing else of the session is in the history's tables.
    let columns = store
        .raw_text("SELECT group_concat(name) FROM pragma_table_info('session_history')")
        .unwrap();
    assert_eq!(
        columns,
        "session_id,name,agent,repo,created_at,ended_at,pull_request"
    );
    for table in ["session_history", "session_states"] {
        let all = store
            .raw_text(&format!(
                "SELECT group_concat(quote(session_id), ' ') FROM {table}"
            ))
            .unwrap();
        assert!(!all.contains("someone") && !all.contains("secret-branch-name"));
    }
    assert_eq!(
        store
            .raw_text("SELECT group_concat(name || repo) FROM session_history")
            .unwrap(),
        "Move dev Mongoinfra"
    );
}

#[test]
fn pull_request_is_true_once_the_session_recorded_one_and_stays_after_discarding() {
    let store = Store::open_in_memory().unwrap();
    let mut s = session("s1", SessionState::Running);
    store.upsert_session_at(&s, at(2, 8, 0)).unwrap();
    assert!(!history(&store, day(2), day(2), at(2, 9, 0)).sessions[0].pull_request);
    s.pr_url = Some("https://example.test/pr/1".into());
    store.upsert_session_at(&s, at(2, 8, 30)).unwrap();
    store.delete_session("s1").unwrap();
    assert!(history(&store, day(2), day(2), at(2, 9, 0)).sessions[0].pull_request);
}

#[test]
fn the_history_json_has_the_shape_of_the_contract() {
    let store = Store::open_in_memory().unwrap();
    store
        .upsert_session_at(&session("s1", SessionState::Running), at(2, 8, 0))
        .unwrap();
    let m = by_model(&[("claude-opus-5-5", 1)]);
    store
        .set_usage_day(
            "s1",
            switchyard_proto::AgentKind::Claude,
            day(2),
            &model_usage(1),
            &m,
        )
        .unwrap();
    let h = history(&store, day(1), day(2), at(2, 9, 0));
    let v = serde_json::to_value(&h).unwrap();
    assert_eq!(v["from"], "2026-01-01");
    assert_eq!(v["to"], "2026-01-02");
    assert_eq!(v["times_since"], "2026-01-02T08:00:00Z");
    assert_eq!(v["entries"][0]["day"], "2026-01-02");
    assert_eq!(v["entries"][0]["model"], "claude-opus-5-5");
    assert_eq!(
        v["entries"][0]["usage"]["unpriced_models"],
        serde_json::json!([])
    );
    let s = &v["sessions"][0];
    for key in [
        "id",
        "name",
        "agent",
        "repo",
        "state",
        "created_at",
        "ended_at",
        "worked_seconds",
        "waited_seconds",
        "pull_request",
    ] {
        assert!(s.get(key).is_some(), "{key} missing in {s}");
    }
    assert_eq!(s["state"], "running");
    assert_eq!(s["repo"], serde_json::Value::Null);
    assert_eq!(s["worked_seconds"], 3600);
}

#[test]
fn replacing_a_sessions_usage_swaps_every_day_and_model_and_leaves_other_sessions() {
    let store = Store::open_in_memory().unwrap();
    store
        .upsert_session(&session("s1", SessionState::Done))
        .unwrap();
    store
        .set_usage_total("s1", switchyard_proto::AgentKind::Claude, day(1), &usage(5))
        .unwrap();
    let old = by_model(&[("a", 10), ("b", 20)]);
    store
        .set_usage_day(
            "s1",
            switchyard_proto::AgentKind::Claude,
            day(2),
            &model_usage(30),
            &old,
        )
        .unwrap();
    store
        .set_usage_total(
            "s2",
            switchyard_proto::AgentKind::Claude,
            day(2),
            &usage(77),
        )
        .unwrap();

    let new = BTreeMap::from([
        (day(2), (model_usage(12), by_model(&[("a", 12)]))),
        (day(3), (model_usage(8), by_model(&[("c", 8)]))),
    ]);
    store
        .replace_session_usage("s1", switchyard_proto::AgentKind::Claude, &new)
        .unwrap();

    // Day 1 is gone, day 2 has only model a, day 3 is new; the other session is as it was.
    assert_eq!(
        entry_summary(&store, 1, 4, at(4, 0, 0)),
        [
            ("s1".into(), 2, Some("a".into()), 12),
            ("s2".into(), 2, None, 77),
            ("s1".into(), 3, Some("c".into()), 8)
        ]
    );
    assert_eq!(store.usage_for_session("s1").unwrap().input_tokens, 20);
    // Replacing with nothing clears the session.
    store
        .replace_session_usage("s1", switchyard_proto::AgentKind::Claude, &BTreeMap::new())
        .unwrap();
    assert_eq!(
        store.usage_for_session("s1").unwrap(),
        TokenUsage::default()
    );
    assert_eq!(store.usage_for_session("s2").unwrap().input_tokens, 77);
}

#[test]
fn the_period_decides_which_times_count() {
    let store = Store::open_in_memory().unwrap();
    let mut s = session("s1", SessionState::Running);
    s.created_at = at(2, 8, 0);
    store.upsert_session_at(&s, at(2, 8, 0)).unwrap();
    // A local day that began at 06:00 UTC and ends at 06:00 UTC the next day.
    let got = store
        .usage_history(day(2), day(2), (at(2, 6, 0), at(3, 6, 0)), at(2, 10, 0))
        .unwrap();
    assert_eq!(got.sessions[0].worked_seconds, Some(2 * 3600));
}

// ---- documents of a later version ----

/// Changes a stored document behind the store's back, as a later version would write it.
fn rewrite(
    path: &std::path::Path,
    table: &str,
    key: &str,
    change: impl Fn(&mut serde_json::Value),
) {
    let conn = rusqlite::Connection::open(path).unwrap();
    let column = match table {
        "sessions" | "settings" | "notes" | "source_items" => "id",
        "repos" => "path",
        _ => "name",
    };
    let text: String = conn
        .query_row(
            &format!("SELECT data FROM {table} WHERE {column} = ?1"),
            [key],
            |r| r.get(0),
        )
        .unwrap();
    let mut doc: serde_json::Value = serde_json::from_str(&text).unwrap();
    change(&mut doc);
    conn.execute(
        &format!("UPDATE {table} SET data = ?2 WHERE {column} = ?1"),
        [key, &doc.to_string()],
    )
    .unwrap();
}

fn host() -> Host {
    Host {
        name: "box".into(),
        ssh_target: "me@box".into(),
        daemon_version: None,
        status: HostStatus::Connected,
        update_command: None,
        claude_path: None,
        codex_path: None,
        opencode_path: None,
    }
}

fn stored(store: &Store, table: &str) -> String {
    store
        .raw_text(&format!("SELECT group_concat(data) FROM {table}"))
        .unwrap()
}

#[test]
fn a_session_with_a_value_of_a_later_version_is_skipped_and_kept() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("s.db");
    {
        let store = Store::open(&path).unwrap();
        store
            .upsert_session(&session("new", SessionState::WaitingOnMe))
            .unwrap();
        store
            .upsert_session(&session("old", SessionState::Running))
            .unwrap();
    }
    rewrite(&path, "sessions", "new", |d| {
        d["waiting_reason"] = "from_the_future".into()
    });
    let store = Store::open(&path).expect("one document does not stop Core");
    let before = stored(&store, "sessions");
    let ids: Vec<String> = store
        .list_sessions()
        .unwrap()
        .into_iter()
        .map(|s| s.id)
        .collect();
    assert_eq!(ids, ["old"]);
    // Asked for by its id it is not "not found", and nothing replaces or removes it.
    for refused in [
        store.get_session("new").map(|_| ()),
        store.upsert_session(&session("new", SessionState::Done)),
        store.delete_session("new"),
    ] {
        assert!(
            matches!(refused, Err(StoreError::NotUnderstood(_))),
            "{refused:?}"
        );
    }
    assert_eq!(stored(&store, "sessions"), before);
}

#[test]
fn settings_and_hosts_of_a_later_version_are_never_replaced() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("s.db");
    {
        let store = Store::open(&path).unwrap();
        store.put_settings(&Settings::default()).unwrap();
        store.upsert_host(&host()).unwrap();
    }
    rewrite(&path, "settings", "1", |d| {
        d["poll_interval_seconds"] = "sometimes".into()
    });
    rewrite(&path, "hosts", "box", |d| d["status"] = "asleep".into());
    let store = Store::open(&path).unwrap();
    assert!(store.list_hosts().unwrap().is_empty());
    for refused in [
        store.get_settings().map(|_| ()),
        store.put_settings(&Settings::default()),
        store.get_host("box").map(|_| ()),
        store.upsert_host(&host()),
    ] {
        assert!(
            matches!(refused, Err(StoreError::NotUnderstood(_))),
            "{refused:?}"
        );
    }
    assert!(stored(&store, "settings").contains("sometimes"));
    assert!(stored(&store, "hosts").contains("asleep"));
}

#[test]
fn fields_of_a_later_version_survive_a_change_by_this_one() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("s.db");
    let mut s = session("a", SessionState::WaitingOnMe);
    s.waiting_reason = Some(WaitingReason::Question);
    s.interruption = Some(Interruption {
        cause: InterruptionCause::AppQuit,
        was_working: true,
        at: ts(),
    });
    Store::open(&path).unwrap().upsert_session(&s).unwrap();
    rewrite(&path, "sessions", "a", |d| {
        d["mood"] = serde_json::json!({"level": 3});
        d["interruption"]["place"] = "kitchen".into();
    });
    let store = Store::open(&path).unwrap();
    let mut read = store.get_session("a").unwrap().unwrap();
    read.name = "renamed".into();
    read.waiting_reason = None;
    store.upsert_session(&read).unwrap();
    let doc: serde_json::Value = serde_json::from_str(&stored(&store, "sessions")).unwrap();
    assert_eq!(doc["mood"]["level"], 3);
    assert_eq!(doc["interruption"]["place"], "kitchen");
    assert_eq!(doc["name"], "renamed");
    // What this version knows and has cleared stays cleared.
    assert!(doc.get("waiting_reason").is_none_or(|v| v.is_null()));
    assert_eq!(store.get_session("a").unwrap().unwrap(), read);
}

/// Version 0.1.4 stored agents that planned first or waited for an approval, with much that this
/// version does not know.
#[test]
fn sessions_of_the_version_with_plans_and_approvals_load() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("s.db");
    Store::open(&path)
        .unwrap()
        .upsert_session(&session("a", SessionState::Running))
        .unwrap();
    for (state, reason, now) in [
        ("planning", None, (SessionState::Running, None)),
        (
            "waiting_on_me",
            Some("plan_ready"),
            (SessionState::WaitingOnMe, Some(WaitingReason::Question)),
        ),
        (
            "waiting_on_me",
            Some("approval"),
            (SessionState::WaitingOnMe, Some(WaitingReason::Question)),
        ),
        (
            "waiting_on_me",
            Some("credentials_unavailable"),
            (SessionState::WaitingOnMe, Some(WaitingReason::Question)),
        ),
    ] {
        rewrite(&path, "sessions", "a", |d| {
            d["state"] = state.into();
            d["waiting_reason"] = reason.into();
            d["policy"] = "balanced".into();
            d["plan_first"] = true.into();
        });
        let store = Store::open(&path).unwrap();
        let read = store.get_session("a").unwrap().unwrap();
        assert_eq!((read.state, read.waiting_reason), now);
        // What is not used any more stays in the database.
        store.upsert_session(&read).unwrap();
        assert!(stored(&store, "sessions").contains("balanced"));
    }
}

/// What a later version added to a stored document is carried over by field name. A field that
/// is read under an old name (`serde(alias)`) would then be written twice, and the document could
/// not be read any more. A field gets a new name only together with a migration. (A value of an
/// enum may have old names.)
#[test]
fn no_stored_type_reads_a_field_under_another_name() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    for dir in ["proto/src", "store/src"] {
        for entry in std::fs::read_dir(root.join(dir)).unwrap().flatten() {
            let path = entry.path();
            if path.extension().is_some_and(|e| e == "rs") {
                let text = std::fs::read_to_string(&path).unwrap();
                let mut lines = text.lines();
                while let Some(line) = lines.next() {
                    // The attribute may go over several lines.
                    let mut after = lines.clone().map(str::trim_start);
                    let named = after
                        .find(|l| !l.starts_with("alias = \"") && !l.starts_with(")]"))
                        .unwrap_or("");
                    assert!(
                        !line.contains("alias = \"")
                            || named.starts_with(|c: char| c.is_ascii_uppercase()),
                        "{} uses a serde alias for a field: {named}",
                        path.display()
                    );
                }
            }
        }
    }
}

#[test]
fn dismiss_source_items_counts_what_it_dismissed_and_skips_the_unknown() {
    let store = Store::open_in_memory().unwrap();
    for id in ["A-1", "A-2", "A-3"] {
        store.upsert_source_item(&item(id)).unwrap();
    }
    store
        .set_source_item_flags("item-A-2", None, Some(true))
        .unwrap();
    let ids = ["item-A-1", "item-A-2", "nope", "item-A-1"].map(String::from);
    assert_eq!(store.dismiss_source_items(&ids).unwrap(), 1);
    let dismissed = |id| store.get_source_item(id).unwrap().unwrap().dismissed;
    assert!(dismissed("item-A-1"));
    assert!(!dismissed("item-A-3"));
}

/// The same Slack message is fetched as whichever of its types counts, and the services word it
/// differently; that is not news about the message.
#[test]
fn a_slack_message_fetched_as_another_type_stays_seen() {
    let store = Store::open_in_memory().unwrap();
    let mut mention = item("C1:1");
    mention.source = SourceKind::Slack;
    mention.status = "mention".into();
    store.upsert_source_item(&mention).unwrap();
    store
        .set_source_item_flags("item-C1:1", Some(true), None)
        .unwrap();
    let mut saved = mention.clone();
    saved.status = "saved".into();
    saved.body = "Body, shortened".into();
    let stored = store.upsert_source_item(&saved).unwrap();
    assert_eq!(stored.status, "saved");
    assert!(stored.seen);
    assert!(stored.changes.is_empty(), "{:?}", stored.changes);
}

fn of_yumdrake(external_id: &str) -> SourceItem {
    SourceItem {
        source: SourceKind::Yumdrake,
        status: "failed".into(),
        ..item(external_id)
    }
}

#[test]
fn settling_an_item_keeps_the_owners_flags_and_tells_of_no_change() {
    let store = Store::open_in_memory().unwrap();
    let mut failed = of_yumdrake("h/1/2");
    failed.dismissed = true;
    failed.changes = vec!["body changed".into()];
    store.upsert_source_item(&failed).unwrap();
    store.settle_source_item(&failed.id).unwrap();
    let settled = store.get_source_item(&failed.id).unwrap().unwrap();
    assert_eq!(
        settled,
        SourceItem {
            status: "settled".into(),
            ..failed
        }
    );
    assert!(store.settle_source_item("nope").is_err());
}

#[test]
fn a_read_that_began_before_the_settling_does_not_undo_it() {
    let store = Store::open_in_memory().unwrap();
    let run = of_yumdrake("h/1/2");
    store.upsert_source_item(&run).unwrap();
    store.settle_source_item(&run.id).unwrap();
    assert_eq!(store.set_source_item_read(&run).unwrap().status, "settled");

    // Another source's status is its own word, whatever it says.
    let ticket = SourceItem {
        status: "settled".into(),
        ..item("A-1")
    };
    store.upsert_source_item(&ticket).unwrap();
    let read = SourceItem {
        status: "Open".into(),
        ..ticket
    };
    assert_eq!(store.set_source_item_read(&read).unwrap().status, "Open");
}

#[test]
fn the_repository_of_a_job_is_replaced_and_kept_for_its_server() {
    let store = Store::open_in_memory().unwrap();
    assert_eq!(store.job_repo("a", "deploy").unwrap(), None);
    store.remember_job_repo("a", "deploy", "/one").unwrap();
    store.remember_job_repo("b", "deploy", "/other").unwrap();
    store.remember_job_repo("a", "deploy", "/two").unwrap();
    assert_eq!(
        store.job_repo("a", "deploy").unwrap().as_deref(),
        Some("/two")
    );
    assert_eq!(
        store.job_repo("b", "deploy").unwrap().as_deref(),
        Some("/other")
    );
}

#[test]
fn a_database_without_the_job_tables_gets_them_on_opening() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("yard.db");
    let version = {
        let store = Store::open(&path).unwrap();
        store.upsert_source_item(&item("A-1")).unwrap();
        store.schema_version().unwrap()
    };
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute_batch("DROP TABLE item_jobs; DROP TABLE job_repos;")
        .unwrap();
    drop(conn);
    let store = Store::open(&path).unwrap();
    assert_eq!(store.schema_version().unwrap(), version);
    assert!(store.get_source_item("item-A-1").unwrap().is_some());
    store.remember_item_job("item-A-1", "deploy").unwrap();
    store.remember_job_repo("a", "deploy", "/one").unwrap();
    assert_eq!(
        store.item_job("item-A-1").unwrap().as_deref(),
        Some("deploy")
    );
}

fn anomaly(id: &str, account: &str, impact_usd: f64, at: chrono::DateTime<Utc>) -> StoredAnomaly {
    StoredAnomaly {
        id: id.into(),
        account: account.into(),
        impact_usd,
        impact_seen_usd: None,
        last_change: at,
        data: format!("{id} data"),
    }
}

#[test]
fn the_cost_question_is_remembered_after_a_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("yard.db");
    let asked = Utc.with_ymd_and_hms(2026, 12, 25, 8, 0, 0).unwrap();
    {
        let store = Store::open(&path).unwrap();
        assert_eq!(store.cost_asked_at("work").unwrap(), None);
        store.note_cost_question("work", asked).unwrap();
    }
    let store = Store::open(&path).unwrap();
    assert_eq!(store.cost_asked_at("work").unwrap(), Some(asked));
    assert_eq!(store.cost_asked_at("home").unwrap(), None);
}

#[test]
fn a_newer_answer_keeps_what_was_seen() {
    let store = Store::open_in_memory().unwrap();
    let first = Utc.with_ymd_and_hms(2026, 12, 20, 0, 0, 0).unwrap();
    let second = Utc.with_ymd_and_hms(2026, 12, 21, 0, 0, 0).unwrap();
    let third = Utc.with_ymd_and_hms(2026, 12, 22, 0, 0, 0).unwrap();
    let fourth = Utc.with_ymd_and_hms(2026, 12, 23, 0, 0, 0).unwrap();
    store
        .save_anomalies("111111111111", &[anomaly("A", "111111111111", 10.0, first)])
        .unwrap();
    store.note_impact_seen("111111111111", "A").unwrap();
    assert_eq!(store.anomalies().unwrap()[0].impact_seen_usd, Some(10.0));

    store
        .save_anomalies(
            "111111111111",
            &[anomaly("A", "111111111111", 10.0, second)],
        )
        .unwrap();
    let kept = &store.anomalies().unwrap()[0];
    assert_eq!(kept.impact_seen_usd, Some(10.0));
    assert_eq!(kept.last_change, first);

    let other_data = StoredAnomaly {
        data: "moved to another service".into(),
        ..anomaly("A", "111111111111", 10.0, third)
    };
    store.save_anomalies("111111111111", &[other_data]).unwrap();
    let rechecked = &store.anomalies().unwrap()[0];
    assert_eq!(rechecked.impact_seen_usd, Some(10.0));
    assert_eq!(rechecked.last_change, third);

    store
        .save_anomalies(
            "111111111111",
            &[anomaly("A", "111111111111", 25.0, fourth)],
        )
        .unwrap();
    let raised = &store.anomalies().unwrap()[0];
    assert_eq!(raised.impact_seen_usd, Some(10.0));
    assert_eq!(raised.impact_usd, 25.0);
    assert_eq!(raised.last_change, fourth);
}

#[test]
fn the_same_anomaly_from_two_accounts_is_two_entries() {
    let store = Store::open_in_memory().unwrap();
    let at = Utc.with_ymd_and_hms(2026, 12, 20, 0, 0, 0).unwrap();
    store
        .save_anomalies("111111111111", &[anomaly("A", "111111111111", 1.0, at)])
        .unwrap();
    store
        .save_anomalies("222222222222", &[anomaly("A", "222222222222", 2.0, at)])
        .unwrap();
    assert_eq!(store.anomalies().unwrap().len(), 2);

    store.note_impact_seen("111111111111", "A").unwrap();
    let seen: Vec<(String, Option<f64>)> = store
        .anomalies()
        .unwrap()
        .into_iter()
        .map(|a| (a.account, a.impact_seen_usd))
        .collect();
    assert_eq!(
        seen,
        vec![
            ("111111111111".to_string(), Some(1.0)),
            ("222222222222".to_string(), None),
        ]
    );
}

#[test]
fn a_repeated_id_does_not_lose_the_answer() {
    let store = Store::open_in_memory().unwrap();
    let at = Utc.with_ymd_and_hms(2026, 12, 20, 0, 0, 0).unwrap();
    store
        .save_anomalies(
            "111111111111",
            &[
                anomaly("A", "111111111111", 1.0, at),
                anomaly("B", "111111111111", 2.0, at),
                anomaly("A", "111111111111", 5.0, at),
            ],
        )
        .unwrap();
    let rows = store.anomalies().unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows.iter().find(|a| a.id == "A").unwrap().impact_usd, 5.0);
}

#[test]
fn an_anomaly_that_is_gone_from_the_answer_is_gone() {
    let store = Store::open_in_memory().unwrap();
    let at = Utc.with_ymd_and_hms(2026, 12, 20, 0, 0, 0).unwrap();
    store
        .save_anomalies(
            "111111111111",
            &[
                anomaly("A", "111111111111", 1.0, at),
                anomaly("B", "111111111111", 2.0, at),
            ],
        )
        .unwrap();
    store
        .save_anomalies("222222222222", &[anomaly("C", "222222222222", 3.0, at)])
        .unwrap();
    store
        .save_anomalies("111111111111", &[anomaly("A", "111111111111", 1.0, at)])
        .unwrap();
    let mut ids: Vec<String> = store
        .anomalies()
        .unwrap()
        .into_iter()
        .map(|a| a.id)
        .collect();
    ids.sort();
    assert_eq!(ids, vec!["A".to_string(), "C".to_string()]);
}

#[test]
fn an_item_is_unlinked_and_the_session_stays() {
    let store = Store::open_in_memory().unwrap();
    store
        .upsert_session(&session("s1", SessionState::Running))
        .unwrap();
    let linked = SourceItem {
        seen: true,
        dismissed: true,
        changes: vec!["Status changed".into()],
        session_id: Some("s1".into()),
        ..item("A-1")
    };
    store.upsert_source_item(&linked).unwrap();

    store.unlink_session("item-A-1").unwrap();

    let after = store.get_source_item("item-A-1").unwrap().unwrap();
    assert_eq!(after.session_id, None);
    assert!(after.seen);
    assert!(after.dismissed);
    assert_eq!(after.changes, vec!["Status changed".to_string()]);
    assert!(store.get_session("s1").unwrap().is_some());
}

#[test]
fn an_older_file_gets_the_tables() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("yard.db");
    let version = {
        let store = Store::open(&path).unwrap();
        store.schema_version().unwrap()
    };
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute_batch("DROP TABLE cost_questions; DROP TABLE anomalies;")
        .unwrap();
    drop(conn);
    let store = Store::open(&path).unwrap();
    assert_eq!(store.schema_version().unwrap(), version);
    let at = Utc.with_ymd_and_hms(2026, 12, 25, 8, 0, 0).unwrap();
    store.note_cost_question("work", at).unwrap();
    store
        .save_anomalies("111111111111", &[anomaly("A", "111111111111", 1.0, at)])
        .unwrap();
    assert_eq!(store.cost_asked_at("work").unwrap(), Some(at));
    assert_eq!(store.anomalies().unwrap().len(), 1);
}

/// What version 3 of the schema added to `V1`, which has the column of version 2 already.
const V3: &str = "CREATE TABLE usage_models (
        session_id TEXT NOT NULL, day TEXT NOT NULL, model TEXT NOT NULL,
        input_tokens INTEGER NOT NULL, output_tokens INTEGER NOT NULL,
        cache_read_tokens INTEGER NOT NULL, cache_write_tokens INTEGER NOT NULL,
        estimated_cost_usd REAL NOT NULL, unpriced_models TEXT NOT NULL DEFAULT '[]',
        PRIMARY KEY (session_id, day, model));
     CREATE INDEX usage_models_day ON usage_models (day);
     CREATE TABLE session_states (
        session_id TEXT NOT NULL, at TEXT NOT NULL, state TEXT NOT NULL);
     CREATE INDEX session_states_session ON session_states (session_id, at);
     CREATE TABLE session_history (
        session_id TEXT PRIMARY KEY, name TEXT, agent TEXT, repo TEXT,
        created_at TEXT, ended_at TEXT, pull_request INTEGER NOT NULL DEFAULT 0);
     CREATE TABLE core_heartbeat (id INTEGER PRIMARY KEY CHECK (id = 1), at TEXT NOT NULL);
     CREATE TABLE recording_gaps (start TEXT NOT NULL, end TEXT NOT NULL);";

#[test]
fn an_old_database_keeps_its_numbers() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("yard.db");
    {
        let conn = rusqlite::Connection::open(&path).unwrap();
        conn.execute_batch(V1).unwrap();
        conn.execute_batch(V3).unwrap();
        // "live" has both records, "unrecorded" only its session (as when version 2 is upgraded in
        // one go), "removed" only its history, "gone" neither.
        for id in ["live", "unrecorded"] {
            let mut s = session(id, SessionState::Running);
            s.agent = AgentKind::Codex;
            conn.execute(
                "INSERT INTO sessions (id, state, agent, source_item_id, created_at, data)
                 VALUES (?1, 'running', 'codex', NULL, '2026-01-02T03:04:05.000000Z', ?2)",
                [id, &serde_json::to_string(&s).unwrap()],
            )
            .unwrap();
        }
        for (id, agent) in [("live", "codex"), ("removed", "claude")] {
            conn.execute(
                "INSERT INTO session_history (session_id, name, agent) VALUES (?1, 's', ?2)",
                [id, agent],
            )
            .unwrap();
        }
        for id in ["live", "unrecorded", "removed", "gone"] {
            for (d, input) in [("2026-01-02", 10), ("2026-01-03", 100)] {
                conn.execute(
                    "INSERT INTO usage VALUES (?1, ?2, ?3, 2, 3, 4, 0.5, '[\"new-model\"]')",
                    rusqlite::params![id, d, input],
                )
                .unwrap();
            }
            conn.execute(
                "INSERT INTO usage_models VALUES (?1, '2026-01-02', 'm', 10, 2, 3, 4, 0.5, '[]')",
                [id],
            )
            .unwrap();
        }
        conn.pragma_update(None, "user_version", 3).unwrap();
    }
    let store = Store::open(&path).unwrap();
    for id in ["live", "unrecorded", "removed", "gone"] {
        assert_eq!(
            store.usage_for_session(id).unwrap(),
            TokenUsage {
                input_tokens: 110,
                output_tokens: 4,
                cache_read_tokens: 6,
                cache_write_tokens: 8,
                estimated_cost_usd: 1.0,
                unpriced_models: vec!["new-model".into()],
            },
            "{id}"
        );
    }
    assert_eq!(store.usage_for_day(day(2)).unwrap().input_tokens, 40);
    drop(store);

    let conn = rusqlite::Connection::open(&path).unwrap();
    let agents = |table: &str| -> Vec<(String, String, i64)> {
        let mut stmt = conn
            .prepare(&format!(
                "SELECT session_id, agent, SUM(input_tokens) FROM {table}
                 GROUP BY session_id, agent ORDER BY session_id"
            ))
            .unwrap();
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)));
        rows.unwrap().map(Result::unwrap).collect()
    };
    let expected = |input: i64| {
        [
            ("gone", ""),
            ("live", "codex"),
            ("removed", "claude"),
            ("unrecorded", "codex"),
        ]
        .map(|(id, agent)| (id.to_string(), agent.to_string(), input))
    };
    assert_eq!(agents("usage"), expected(110));
    assert_eq!(agents("usage_models"), expected(10));
    drop(conn);
    let store = Store::open(&path).unwrap();
    let history = history(&store, day(1), day(4), at(4, 12, 0));
    let named: std::collections::BTreeSet<(&str, Option<AgentKind>)> = history
        .entries
        .iter()
        .map(|e| (e.session_id.as_str(), e.agent))
        .collect();
    let (claude, codex) = (Some(AgentKind::Claude), Some(AgentKind::Codex));
    assert_eq!(
        named.into_iter().collect::<Vec<_>>(),
        [
            ("gone", None),
            ("live", codex),
            ("removed", claude),
            ("unrecorded", codex)
        ]
    );
}

fn input_of(store: &Store, id: &str, agent: AgentKind) -> u64 {
    store
        .usage_for_session_engine(id, agent)
        .unwrap()
        .input_tokens
}

#[test]
fn a_new_reading_of_one_engine_leaves_the_other() {
    use AgentKind::{Claude, Codex};
    let store = Store::open_in_memory().unwrap();
    let reading = |d: u32, model: &str, input: u64| {
        BTreeMap::from([(day(d), (model_usage(input), by_model(&[(model, input)])))])
    };
    // the same model name in both engines: their rows still stay apart
    store
        .replace_session_usage("s1", Claude, &reading(2, "m", 10))
        .unwrap();
    store
        .replace_session_usage("s1", Codex, &reading(2, "m", 200))
        .unwrap();
    assert_eq!(
        (
            input_of(&store, "s1", Claude),
            input_of(&store, "s1", Codex)
        ),
        (10, 200)
    );
    let sums = || {
        let of_session = store.usage_for_session("s1").unwrap().input_tokens;
        let of_day = store.usage_for_day(day(2)).unwrap().input_tokens;
        let by_session = store.usage_by_session_for_day(day(2)).unwrap();
        let of_session_day = store.usage_for_session_day("s1", day(2)).unwrap();
        [
            of_session,
            of_day,
            by_session["s1"].input_tokens,
            of_session_day.map_or(0, |u| u.input_tokens),
        ]
    };
    assert_eq!(sums(), [210; 4]);

    // another day in the new reading: only the engine's own days go
    store
        .replace_session_usage("s1", Claude, &reading(3, "m", 30))
        .unwrap();
    assert_eq!(
        (
            input_of(&store, "s1", Claude),
            input_of(&store, "s1", Codex)
        ),
        (30, 200)
    );
    store
        .set_usage_day(
            "s1",
            Claude,
            day(2),
            &model_usage(5),
            &by_model(&[("m", 5)]),
        )
        .unwrap();
    store
        .set_usage_total("s1", Claude, day(2), &model_usage(6))
        .unwrap();
    assert_eq!(
        (
            input_of(&store, "s1", Claude),
            input_of(&store, "s1", Codex)
        ),
        (36, 200)
    );
    let rows: Vec<(String, u64)> = store
        .usage_by_agent_and_model()
        .unwrap()
        .into_iter()
        .map(|row| (format!("{:?}", row.agent), row.usage.input_tokens))
        .collect();
    assert_eq!(
        rows,
        [("Some(Claude)".into(), 35), ("Some(Codex)".into(), 200)]
    );

    // what an agent reports itself adds to its own engine
    let totals = UsageTotals {
        conversation_id: "ses_1".into(),
        model: "m".into(),
        input_tokens: 7,
        ..Default::default()
    };
    store
        .count_usage("s1", AgentKind::Opencode, day(2), &totals)
        .unwrap();
    assert_eq!(input_of(&store, "s1", AgentKind::Opencode), 7);
    assert_eq!(input_of(&store, "s1", Codex), 200);
}

#[test]
fn the_history_names_each_engine_of_an_agent() {
    let store = Store::open_in_memory().unwrap();
    store
        .upsert_session(&session("s1", SessionState::Running))
        .unwrap();
    store
        .set_usage_day(
            "s1",
            AgentKind::Claude,
            day(2),
            &model_usage(10),
            &by_model(&[("opus", 10)]),
        )
        .unwrap();
    // the same day, without models
    store
        .set_usage_total("s1", AgentKind::Codex, day(2), &model_usage(200))
        .unwrap();
    let history = history(&store, day(1), day(3), at(3, 0, 0));
    let parts: Vec<(Option<AgentKind>, Option<&str>, u64)> = history
        .entries
        .iter()
        .map(|e| (e.agent, e.model.as_deref(), e.usage.input_tokens))
        .collect();
    assert_eq!(
        parts,
        [
            (Some(AgentKind::Claude), Some("opus"), 10),
            (Some(AgentKind::Codex), None, 200),
        ]
    );
}
