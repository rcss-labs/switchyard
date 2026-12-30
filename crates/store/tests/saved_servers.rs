//! The connections saved in Settings, and which of them an agent was lent.

use switchyard_store::{SavedServer, Store, StoredServer};

fn saved(id: &str, position: i64, data: &str) -> SavedServer {
    SavedServer {
        id: id.into(),
        position,
        data: data.into(),
    }
}

fn ids(servers: &[SavedServer]) -> Vec<&str> {
    servers.iter().map(|s| s.id.as_str()).collect()
}

#[test]
fn the_book_and_the_grants_survive_opening_again() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("yard.db");
    {
        let store = Store::open(&path).unwrap();
        store.put_saved_server(&saved("b", 1, "{}")).unwrap();
        store.put_saved_server(&saved("a", 2, "{}")).unwrap();
        store.put_saved_server(&saved("b", 9, "{\"v\":2}")).unwrap();
        store.set_grants("s1", &["a".into(), "b".into()]).unwrap();
        store.set_grants("s2", &["a".into()]).unwrap();
        store.set_grants("s1", &["b".into()]).unwrap();
    }
    let store = Store::open(&path).unwrap();
    let book = store.saved_servers().unwrap();
    assert_eq!(ids(&book), ["b", "a"]);
    assert_eq!((book[0].position, book[0].data.as_str()), (1, "{\"v\":2}"));
    assert_eq!(ids(&store.saved_servers_of("s1").unwrap()), ["b"]);
    assert_eq!(ids(&store.saved_servers_of("s2").unwrap()), ["a"]);
    assert!(store.saved_servers_of("s3").unwrap().is_empty());
    assert_eq!(store.sessions_with_grants().unwrap(), ["s1", "s2"]);
}

#[test]
fn a_deleted_connection_takes_its_grants_along_and_a_session_only_its_own() {
    let store = Store::open_in_memory().unwrap();
    for (position, id) in ["a", "b"].into_iter().enumerate() {
        store
            .put_saved_server(&saved(id, position as i64, "{}"))
            .unwrap();
    }
    store.set_grants("s1", &["a".into(), "b".into()]).unwrap();
    store.set_grants("s2", &["a".into(), "b".into()]).unwrap();
    assert!(store.delete_grants_of("s1").unwrap());
    assert!(!store.delete_grants_of("s1").unwrap());
    assert_eq!(ids(&store.saved_servers().unwrap()), ["a", "b"]);
    assert_eq!(ids(&store.saved_servers_of("s2").unwrap()), ["a", "b"]);
    assert!(store.delete_saved_server("a").unwrap());
    assert!(!store.delete_saved_server("a").unwrap());
    store.put_saved_server(&saved("a", 3, "{}")).unwrap();
    assert_eq!(ids(&store.saved_servers_of("s2").unwrap()), ["b"]);
}

/// An older version deletes what is noted in the table it knows, and rows of sessions that it
/// does not find: nothing of the book may stand there.
#[test]
fn nothing_of_the_book_is_where_an_older_version_deletes() {
    let store = Store::open_in_memory().unwrap();
    store.put_saved_server(&saved("a", 0, "{}")).unwrap();
    store
        .put_server(&StoredServer {
            session_id: "s1".into(),
            id: "x".into(),
            position: 0,
            data: "{}".into(),
        })
        .unwrap();
    store.note_secret_leftover("saved.a.1").unwrap();
    store.note_secret_leftover("s1.x.1").unwrap();
    assert_eq!(store.secret_leftovers().unwrap(), ["s1.x.1"]);
    assert_eq!(store.saved_secret_leftovers().unwrap(), ["saved.a.1"]);
    assert_eq!(store.sessions_with_servers().unwrap(), ["s1"]);
    assert!(store.delete_servers_of("saved").unwrap().is_empty());
    assert_eq!(ids(&store.saved_servers().unwrap()), ["a"]);
    store.clear_secret_leftover("saved.a.1").unwrap();
    assert!(store.saved_secret_leftovers().unwrap().is_empty());
    assert_eq!(store.secret_leftovers().unwrap(), ["s1.x.1"]);
}
