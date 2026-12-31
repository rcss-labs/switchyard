//! What the Jira boards keep: the tickets that were sent, and the items only a board put there.

use chrono::{TimeZone, Utc};
use switchyard_proto::*;
use switchyard_store::{Store, StoredSend};

fn send(key: &str, board_id: u64) -> StoredSend {
    StoredSend {
        board_id,
        send: BoardSend {
            key: key.into(),
            title: "Fix login".into(),
            step: SendStep::Move,
            state: SendState::Running,
            problem: None,
            session_id: None,
            suggestion: None,
        },
        repo_path: Some("/r".into()),
        base_branch: None,
        branch: None,
        starting_since: None,
    }
}

fn item(key: &str, title: &str) -> SourceItem {
    SourceItem {
        id: format!("jira:{key}"),
        source: SourceKind::Jira,
        external_id: key.into(),
        url: format!("https://example.com/browse/{key}"),
        title: title.into(),
        body: String::new(),
        status: "To Do".into(),
        seen: false,
        dismissed: false,
        changes: vec![],
        session_id: None,
        detail: None,
        updated_at: Utc.with_ymd_and_hms(2026, 1, 2, 3, 4, 5).unwrap(),
    }
}

#[test]
fn sends_and_notes_are_there_after_opening_again_also_in_a_database_without_them() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("switchyard.db");
    {
        let store = Store::open(&path).unwrap();
        store.put_board_send(&send("FIX-2", 7)).unwrap();
        store.put_board_send(&send("FIX-1", 7)).unwrap();
        assert!(store.put_board_item(&item("FIX-1", "Fix login")).unwrap());
    }
    let store = Store::open(&path).unwrap();
    // In the order they were first sent, and a later step does not move one.
    let mut first = send("FIX-2", 7);
    first.send.step = SendStep::Start;
    store.put_board_send(&first).unwrap();
    let keys: Vec<_> = store.board_sends().unwrap();
    assert_eq!(keys, [first.clone(), send("FIX-1", 7)]);
    assert_eq!(store.board_send("FIX-2").unwrap(), Some(first));
    store.delete_board_send("FIX-2").unwrap();
    store.delete_board_send("FIX-2").unwrap();
    assert_eq!(store.board_sends().unwrap().len(), 1);
    assert!(store.board_items().unwrap().contains("jira:FIX-1"));
    assert!(store.delete_board_item("jira:FIX-1").unwrap());
    assert!(!store.delete_board_item("jira:FIX-1").unwrap());

    // An item that is there is neither written nor noted.
    assert!(!store.put_board_item(&item("FIX-1", "another")).unwrap());
    assert!(store.board_items().unwrap().is_empty());
    let kept = store.get_source_item("jira:FIX-1").unwrap().unwrap();
    assert_eq!(kept.title, "Fix login");

    // A database of an earlier version has neither table.
    drop(store);
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute_batch("DROP TABLE board_sends; DROP TABLE board_items;")
        .unwrap();
    drop(conn);
    let store = Store::open(&path).unwrap();
    assert!(store.board_sends().unwrap().is_empty());
}

#[test]
fn the_repositories_chosen_for_a_project_are_kept_for_its_site() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("switchyard.db");
    let version = Store::open(&path).unwrap().schema_version().unwrap();
    // A database of an earlier version has no such table, and that version still opens this one.
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute_batch("DROP TABLE board_repos;").unwrap();
    drop(conn);
    let store = Store::open(&path).unwrap();
    assert_eq!(store.schema_version().unwrap(), version);

    for repo in ["/one", "/two", "/one"] {
        store.remember_board_repo("a", "FIX", repo).unwrap();
    }
    drop(store);
    let store = Store::open(&path).unwrap();
    let chosen = |site, project, repo| store.is_board_repo(site, project, repo).unwrap();
    assert!(chosen("a", "FIX", "/one") && chosen("a", "FIX", "/two"));
    assert!(!chosen("a", "FIX", "/three"));
    assert!(!chosen("a", "OPS", "/one"));
    assert!(!chosen("b", "FIX", "/one"));
}
