use switchyard_store::{Store, StoredServer};

fn server(session: &str, id: &str, position: i64, data: &str) -> StoredServer {
    StoredServer {
        session_id: session.into(),
        id: id.into(),
        position,
        data: data.into(),
    }
}

fn ids(servers: &[StoredServer]) -> Vec<&str> {
    servers.iter().map(|s| s.id.as_str()).collect()
}

#[test]
fn servers_come_back_in_the_order_added_after_a_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("yard.db");
    {
        let store = Store::open(&path).unwrap();
        store
            .put_server(&server("s1", "c", 0, "{\"n\":\"c\"}"))
            .unwrap();
        store
            .put_server(&server("s1", "a", 1, "{\"n\":\"a\"}"))
            .unwrap();
        store
            .put_server(&server("s1", "b", 2, "{\"n\":\"b\"}"))
            .unwrap();
        store.put_server(&server("s2", "x", 0, "{}")).unwrap();
    }
    let store = Store::open(&path).unwrap();
    let found = store.servers_of("s1").unwrap();
    assert_eq!(ids(&found), ["c", "a", "b"]);
    assert_eq!(found[1], server("s1", "a", 1, "{\"n\":\"a\"}"));
    assert_eq!(ids(&store.servers_of("s2").unwrap()), ["x"]);
    assert!(store.servers_of("nobody").unwrap().is_empty());
}

#[test]
fn a_changed_server_keeps_its_place() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("yard.db");
    {
        let store = Store::open(&path).unwrap();
        store
            .put_server(&server("s1", "a", 0, "{\"v\":1}"))
            .unwrap();
        store.put_server(&server("s1", "b", 1, "{}")).unwrap();
        store.put_server(&server("s1", "c", 2, "{}")).unwrap();
        store
            .put_server(&server("s1", "a", 99, "{\"v\":2}"))
            .unwrap();
    }
    let store = Store::open(&path).unwrap();
    let found = store.servers_of("s1").unwrap();
    assert_eq!(ids(&found), ["a", "b", "c"]);
    assert_eq!(found[0].data, "{\"v\":2}");
    assert_eq!(found[0].position, 0);
}

#[test]
fn deleting_a_sessions_servers_answers_their_ids() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path().join("yard.db")).unwrap();
    store.put_server(&server("s1", "b", 0, "{}")).unwrap();
    store.put_server(&server("s1", "a", 1, "{}")).unwrap();
    store.put_server(&server("s2", "c", 0, "{}")).unwrap();

    assert!(store.delete_server("s1", "a").unwrap());
    assert!(!store.delete_server("s1", "a").unwrap());
    assert_eq!(store.delete_servers_of("s1").unwrap(), ["b"]);
    assert!(store.servers_of("s1").unwrap().is_empty());
    assert!(store.delete_servers_of("s1").unwrap().is_empty());
    assert_eq!(ids(&store.servers_of("s2").unwrap()), ["c"]);
    assert_eq!(store.sessions_with_servers().unwrap(), ["s2"]);
}

#[test]
fn a_leftover_is_kept_until_cleared() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("yard.db");
    {
        let store = Store::open(&path).unwrap();
        store.note_secret_leftover("s1.a").unwrap();
        store.note_secret_leftover("s1.a").unwrap();
        store.note_secret_leftover("s2.b").unwrap();
    }
    let store = Store::open(&path).unwrap();
    assert_eq!(store.secret_leftovers().unwrap(), ["s1.a", "s2.b"]);
    store.clear_secret_leftover("s1.a").unwrap();
    drop(store);
    let store = Store::open(&path).unwrap();
    assert_eq!(store.secret_leftovers().unwrap(), ["s2.b"]);
}

#[test]
fn an_older_file_gets_the_tables() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("yard.db");
    let version = Store::open(&path).unwrap().schema_version().unwrap();
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute_batch("DROP TABLE session_servers; DROP TABLE server_secret_leftovers;")
        .unwrap();
    drop(conn);

    let store = Store::open(&path).unwrap();
    assert_eq!(store.schema_version().unwrap(), version);
    store.put_server(&server("s1", "a", 0, "{}")).unwrap();
    store.note_secret_leftover("s1.a").unwrap();
    drop(store);
    let store = Store::open(&path).unwrap();
    assert_eq!(ids(&store.servers_of("s1").unwrap()), ["a"]);
    assert_eq!(store.secret_leftovers().unwrap(), ["s1.a"]);
}

#[test]
fn the_schema_version_is_unchanged() {
    let store = Store::open_in_memory().unwrap();
    assert_eq!(store.schema_version().unwrap(), 3);
}
