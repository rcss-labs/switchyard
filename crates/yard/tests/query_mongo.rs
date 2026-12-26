//! MongoDB as `yard query` speaks it: what may be sent, the login and one command.

#[path = "support/mongo_script.rs"]
mod mongo_script;

use bson::{doc, Bson, Document};
use mongo_script::{connect, md5_password, Cheat, Fake, Log, Scripted, PASSWORD, USER};
use std::io::{Cursor, Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use yard::query::mongo::{command, privileges, run, start, Session};
use yard::query::{Ended, Failed, Go, Limits, Login, Refusal, RowSink, Secret};

fn sent(text: &str) -> Document {
    command(text, 500, 30)
        .unwrap_or_else(|refusal| panic!("{text}: {refusal}"))
        .document()
        .clone()
}

fn refused(text: &str) -> Refusal {
    match command(text, 500, 30) {
        Ok(command) => panic!("{text} would be sent as {}", command.document()),
        Err(refusal) => refusal,
    }
}

#[derive(Default)]
struct Sink {
    documents: Vec<Document>,
}

impl RowSink for Sink {
    fn columns(&mut self, _names: &[String]) {
        panic!("MongoDB hands over documents");
    }
    fn row(&mut self, _values: &[Option<&[u8]>]) -> Go {
        panic!("MongoDB hands over documents");
    }
    fn document(&mut self, document: &Document) -> Go {
        self.documents.push(document.clone());
        Go::More
    }
}

/// A login with the test's password; the count says how often it was asked for.
fn login(fake: Fake) -> (Result<Session, Failed>, Arc<Mutex<Log>>, usize) {
    let (stream, log) = connect(fake);
    let who = Login {
        user: USER.into(),
        database: "shop".into(),
    };
    let mut asked = 0;
    let session = start(
        stream,
        &who,
        &mut || {
            asked += 1;
            Ok(Secret::new(PASSWORD.into()))
        },
        &Limits::default(),
    );
    (session, log, asked)
}

fn session(fake: Fake) -> (Session, Arc<Mutex<Log>>) {
    let (session, log, _) = login(fake);
    match session {
        Ok(session) => (session, log),
        Err(failed) => panic!("no session: {failed:?}"),
    }
}

fn ask(session: &mut Session, text: &str, rows: u32) -> (Result<Ended, Failed>, Vec<Document>) {
    let mut sink = Sink::default();
    let ended = run(session, command(text, rows, 30).unwrap(), &mut sink);
    (ended, sink.documents)
}

#[test]
fn only_reading_commands_pass() {
    for name in [
        "find",
        "aggregate",
        "count",
        "distinct",
        "listCollections",
        "listIndexes",
        "listDatabases",
        "collStats",
        "dbStats",
    ] {
        let pipeline = if name == "aggregate" {
            r#","pipeline":[]"#
        } else {
            ""
        };
        let plain = format!(r#"{{"{name}":"orders"{pipeline}}}"#);
        assert_eq!(sent(&plain).keys().next().unwrap(), name);
        let explained = format!(r#"{{"explain":{plain},"verbosity":"queryPlanner"}}"#);
        assert_eq!(sent(&explained).keys().next().unwrap(), "explain");
    }
    for name in [
        "insert",
        "update",
        "delete",
        "findAndModify",
        "mapReduce",
        "createIndexes",
        "drop",
        "eval",
        "getMore",
        "killCursors",
        "hello",
        "Find",
        "collstats",
    ] {
        let not = Refusal::NotAllowed(name.into());
        assert_eq!(refused(&format!(r#"{{"{name}":"orders"}}"#)), not);
        assert_eq!(refused(&format!(r#"{{"explain":{{"{name}":"o"}}}}"#)), not);
    }
    // The first key is the command, wherever a reading one stands.
    assert_eq!(
        refused(r#"{"drop":"orders","find":"orders"}"#),
        Refusal::NotAllowed("drop".into())
    );
    assert_eq!(
        refused(r#"{"explain":{"explain":{"find":"o"}}}"#),
        Refusal::NotAllowed("explain".into())
    );
    for text in [
        "{}",
        "[1]",
        "find",
        r#"{"find":"o"} x"#,
        r#"{"explain":"o"}"#,
    ] {
        assert!(matches!(refused(text), Refusal::Invalid(_)), "{text}");
    }
}

#[test]
fn a_writing_or_scripting_key_is_found_at_any_depth() {
    for (text, key) in [
        (
            r#"{"aggregate":"o","pipeline":[{"$match":{}},{"$out":"copy"}]}"#,
            "$out",
        ),
        (
            r#"{"aggregate":"o","pipeline":[{"$facet":{"a":[{"$merge":{"into":"c"}}]}}]}"#,
            "$merge",
        ),
        (
            r#"{"aggregate":"o","pipeline":[{"$unionWith":{"coll":"c","pipeline":[{"$out":{"db":"x","coll":"y"}}]}}]}"#,
            "$out",
        ),
        (
            r#"{"explain":{"aggregate":"o","pipeline":[{"$out":"copy"}]}}"#,
            "$out",
        ),
    ] {
        assert_eq!(refused(text), Refusal::Writes(key.into()), "{text}");
    }
    for (text, key) in [
        (
            r#"{"aggregate":"o","pipeline":[{"$lookup":{"from":"c","as":"a","pipeline":[{"$match":{"$where":"1"}}]}}]}"#,
            "$where",
        ),
        (
            r#"{"find":"o","filter":{"$expr":{"$function":{"body":"f","args":[],"lang":"js"}}}}"#,
            "$function",
        ),
        (
            r#"{"aggregate":"o","pipeline":[{"$group":{"_id":1,"n":{"$accumulator":{}}}}]}"#,
            "$accumulator",
        ),
        // Extended JSON that is JavaScript, also without a key that says so.
        (
            r#"{"find":"o","filter":{"a":{"$code":"sleep(1)"}}}"#,
            "$code",
        ),
        (
            r#"{"find":"o","filter":{"a":[{"$code":"f","$scope":{}}]}}"#,
            "$code",
        ),
        (
            r#"{"find":"o","filter":{"a":{"$scope":{},"$code":"f"}}}"#,
            "$code",
        ),
    ] {
        assert_eq!(refused(text), Refusal::Script(key.into()), "{text}");
    }
    // What the server itself uses runs JavaScript from plain strings.
    for key in [
        "$_internalJsEmit",
        "$_internalJsReduce",
        "$_internalAnything",
    ] {
        for text in [
            format!(r#"{{"find":"o","filter":{{"a":[{{"{key}":{{"eval":"f"}}}}]}}}}"#),
            format!(r#"{{"aggregate":"o","pipeline":[{{"{key}":{{}}}}]}}"#),
        ] {
            assert_eq!(refused(&text), Refusal::Script(key.into()), "{text}");
        }
    }
    // It waits for changes on a cursor that stays open.
    assert!(matches!(
        refused(r#"{"aggregate":"o","pipeline":[{"$changeStream":{}}]}"#),
        Refusal::Invalid(_)
    ));
}

#[test]
fn a_value_that_only_looks_like_one_passes() {
    let document =
        sent(r#"{"find":"c","filter":{"note":"$out","at":{"$date":"2026-01-01T00:00:00Z"}}}"#);
    let filter = document.get_document("filter").unwrap();
    assert_eq!(filter.get_str("note").unwrap(), "$out");
    assert!(matches!(filter.get("at"), Some(Bson::DateTime(_))));
    // What only reads is the login's to allow: other databases and the server's state.
    for text in [
        r#"{"aggregate":1,"pipeline":[{"$currentOp":{}}]}"#,
        r#"{"aggregate":"o","pipeline":[{"$listSessions":{}}]}"#,
        r#"{"aggregate":"o","pipeline":[{"$lookup":{"from":{"db":"config","coll":"c"},"as":"a","pipeline":[]}}]}"#,
    ] {
        sent(text);
    }
}

#[test]
fn what_is_checked_is_what_is_sent() {
    // A key written twice counts once, with its last value: the one that was checked.
    assert_eq!(
        refused(r#"{"find":"o","filter":{},"filter":{"$where":"1"}}"#),
        Refusal::Script("$where".into())
    );
    let document = sent(r#"{"find":"o","filter":{"$where":"1"},"filter":{"a":1}}"#);
    assert_eq!(document.get_document("filter").unwrap(), &doc! {"a": 1});
    assert_eq!(
        refused(r#"{"find":"o","find":{"$out":"x"}}"#),
        Refusal::Writes("$out".into())
    );
    assert!(matches!(
        refused(r#"{"find":"o","filter":{"a\u0000b":1}}"#),
        Refusal::Invalid(_)
    ));
}

#[test]
fn options_that_write_or_keep_a_cursor_are_not_the_agents() {
    for text in [
        r#"{"find":"o","$db":"other"}"#,
        r#"{"$db":"other","find":"o"}"#,
        r#"{"listDatabases":1,"$db":"shop"}"#,
        r#"{"explain":{"find":"o","$db":"other"}}"#,
    ] {
        assert_eq!(refused(text), Refusal::Key("$db".into()), "{text}");
    }
    for key in [
        "$readPreference",
        "$clusterTime",
        "lsid",
        "txnNumber",
        "startTransaction",
        "autocommit",
        "writeConcern",
        "bypassDocumentValidation",
        "tailable",
        "awaitData",
        "noCursorTimeout",
        "exchange",
    ] {
        let not = Refusal::Key(key.into());
        assert_eq!(refused(&format!(r#"{{"find":"o","{key}":true}}"#)), not);
        let inner = format!(r#"{{"explain":{{"find":"o","{key}":true}}}}"#);
        assert_eq!(refused(&inner), not);
    }
    let allowed = sent(r#"{"aggregate":"o","pipeline":[],"allowDiskUse":true}"#);
    assert!(allowed.get_bool("allowDiskUse").unwrap());
}

#[test]
fn the_limit_is_ours() {
    let limit = |text: &str| {
        let document = command(text, 500, 30).unwrap().document().clone();
        let number = |key: &str| match document.get(key) {
            Some(Bson::Int32(n)) => i64::from(*n),
            Some(Bson::Int64(n)) => *n,
            other => panic!("{key} is {other:?}"),
        };
        // With it a server hides that its 16 MB cut the answer.
        assert!(!document.contains_key("singleBatch"));
        assert_eq!(number("limit"), number("batchSize"));
        assert_eq!(number("maxTimeMS"), 30_000);
        number("limit")
    };
    assert_eq!(limit(r#"{"find":"o","limit":1000000}"#), 501);
    assert_eq!(limit(r#"{"find":"o"}"#), 501);
    assert_eq!(
        limit(r#"{"find":"o","limit":3,"singleBatch":true,"batchSize":9}"#),
        3
    );
    assert_eq!(limit(r#"{"find":"o","limit":0,"maxTimeMS":0}"#), 501);
    assert_eq!(limit(r#"{"find":"o","limit":-1}"#), 501);

    let document = sent(
        r#"{"aggregate":"o","pipeline":[{"$limit":100000}],"cursor":{"batchSize":100000},"maxTimeMS":999999}"#,
    );
    let stages = document.get_array("pipeline").unwrap();
    assert_eq!(stages.len(), 2);
    assert_eq!(stages[1], Bson::Document(doc! {"$limit": 501_i64}));
    assert_eq!(
        document.get_document("cursor").unwrap(),
        &doc! {"batchSize": 501_i64}
    );
    assert!(!document.contains_key("$db"));
    assert_eq!(document.get_i64("maxTimeMS").unwrap(), 30_000);
    assert!(matches!(
        refused(r#"{"aggregate":"o","pipeline":{}}"#),
        Refusal::Invalid(_)
    ));
    let explained = sent(r#"{"explain":{"find":"o","singleBatch":true}}"#);
    assert!(!explained
        .get_document("explain")
        .unwrap()
        .contains_key("singleBatch"));
    // 0 would be no limit at all.
    let document = command(r#"{"count":"o"}"#, 500, 0)
        .unwrap()
        .document()
        .clone();
    assert_eq!(document.get_i64("maxTimeMS").unwrap(), 1000);
    for name in ["listCollections", "listIndexes"] {
        let document = sent(&format!(r#"{{"{name}":"o"}}"#));
        assert_eq!(
            document.get_document("cursor").unwrap(),
            &doc! {"batchSize": 501_i64}
        );
    }
}

#[test]
#[allow(non_snake_case)]
fn listDatabases_goes_to_admin() {
    assert_eq!(
        sent(r#"{"listDatabases":1}"#).get_str("$db").unwrap(),
        "admin"
    );
    let (mut session, log) = session(Fake::default());
    ask(&mut session, r#"{"listDatabases":1}"#, 500).0.unwrap();
    ask(&mut session, r#"{"count":"o"}"#, 500).0.unwrap();
    let log = log.lock().unwrap();
    let dbs: Vec<&str> = log
        .requests
        .iter()
        .rev()
        .take(2)
        .map(|request| request.get_str("$db").unwrap())
        .collect();
    assert_eq!(dbs, ["shop", "admin"]);
}

#[test]
fn deep_or_huge_input_is_refused() {
    let nested = |levels: usize| {
        // The command and the filter are two levels themselves.
        let inner = levels - 2;
        format!(
            r#"{{"find":"o","filter":{{"a":{}1{}}}}}"#,
            "[".repeat(inner),
            "]".repeat(inner)
        )
    };
    sent(&nested(100));
    assert!(matches!(refused(&nested(101)), Refusal::Invalid(_)));
    assert!(matches!(refused(&nested(200_000)), Refusal::Invalid(_)));
    // Brackets inside a text are no levels.
    sent(&format!(
        r#"{{"find":"o","filter":{{"a":"\"{}"}}}}"#,
        "[".repeat(200)
    ));
    let huge = format!(r#"{{"find":"o","comment":"{}"}}"#, "x".repeat(1 << 20));
    assert!(matches!(refused(&huge), Refusal::Invalid(_)));
}

#[test]
fn scram_256_then_scram_1() {
    for (mechanisms, chosen) in [
        (vec!["SCRAM-SHA-1", "SCRAM-SHA-256"], "SCRAM-SHA-256"),
        (vec!["SCRAM-SHA-1"], "SCRAM-SHA-1"),
        (vec![], "SCRAM-SHA-1"),
    ] {
        let (session, log, asked) = login(Fake {
            mechanisms,
            ..Fake::default()
        });
        assert!(session.is_ok(), "{chosen}: {:?}", session.err());
        assert_eq!(asked, 1);
        let log = log.lock().unwrap();
        let start = log
            .requests
            .iter()
            .find(|request| request.contains_key("saslStart"))
            .unwrap();
        assert_eq!(start.get_str("mechanism").unwrap(), chosen);
        assert_eq!(start.get_str("$db").unwrap(), "admin");
        for secret in [PASSWORD.to_owned(), md5_password()] {
            assert!(!log
                .bytes
                .windows(secret.len())
                .any(|window| window == secret.as_bytes()));
        }
    }
    let (session, _, asked) = login(Fake {
        mechanisms: vec!["GSSAPI"],
        ..Fake::default()
    });
    assert!(matches!(session, Err(Failed::Unsupported(_))));
    assert_eq!(asked, 0);
}

#[test]
fn a_deployment_without_login_is_not_asked() {
    let (session, log, asked) = login(Fake {
        open: true,
        ..Fake::default()
    });
    assert!(session.is_ok());
    assert_eq!(asked, 0);
    assert!(!log
        .lock()
        .unwrap()
        .names()
        .contains(&"saslStart".to_owned()));
}

#[test]
fn a_server_that_cannot_prove_itself_is_not_believed() {
    for (cheat, iterations) in [
        (Cheat::No, 4095),
        (Cheat::Signature, 4096),
        (Cheat::Silent, 4096),
        (Cheat::Nonce, 4096),
        (Cheat::No, 1),
        (Cheat::No, 1_000_001),
        (Cheat::No, u32::MAX),
    ] {
        for mechanisms in [vec!["SCRAM-SHA-256"], vec!["SCRAM-SHA-1"]] {
            let (session, _, _) = login(Fake {
                mechanisms,
                cheat,
                iterations,
                ..Fake::default()
            });
            assert!(matches!(session, Err(Failed::Protocol)), "{iterations}");
        }
        let (session, log, _) = login(Fake {
            cheat,
            iterations,
            ..Fake::default()
        });
        assert!(matches!(session, Err(Failed::Protocol)));
        if cheat != Cheat::Signature && cheat != Cheat::Silent {
            // No proof of the password was sent.
            assert!(!log
                .lock()
                .unwrap()
                .names()
                .contains(&"saslContinue".to_owned()));
        }
    }
}

#[test]
fn a_refused_login_is_refused_once() {
    let (stream, log) = connect(Fake::default());
    let who = Login {
        user: USER.into(),
        database: "shop".into(),
    };
    let session = start(
        stream,
        &who,
        &mut || Ok(Secret::new("wrong".into())),
        &Limits::default(),
    );
    assert!(matches!(session, Err(Failed::Refused)));
    let names = log.lock().unwrap().names();
    assert_eq!(names.iter().filter(|name| *name == "saslStart").count(), 1);
}

fn batch(namespace: &str, id: i64, count: i32) -> Document {
    let documents: Vec<Bson> = (0..count).map(|n| Bson::Document(doc! {"n": n})).collect();
    doc! {"ok": 1.0, "cursor": {"firstBatch": documents, "id": id, "ns": namespace}}
}

#[test]
fn an_open_cursor_is_killed_and_never_continued() {
    let (mut session, log) = session(Fake {
        answer: Box::new(|request| match request.keys().next().unwrap().as_str() {
            "aggregate" => batch("shop.orders.old", 77, 2),
            "listCollections" => batch("shop.$cmd.listCollections", 0, 4),
            "count" => doc! {"n": 5, "ok": 1.0, "operationTime": 1, "$clusterTime": {}},
            _ => doc! {"ok": 1.0},
        }),
        ..Fake::default()
    });
    let (ended, documents) = ask(
        &mut session,
        r#"{"aggregate":"orders.old","pipeline":[]}"#,
        500,
    );
    assert!(ended.unwrap().more);
    assert_eq!(documents, [doc! {"n": 0}, doc! {"n": 1}]);
    // One row more than asked for says that there are more, and is not handed over.
    let (ended, documents) = ask(&mut session, r#"{"listCollections":1}"#, 3);
    assert!(ended.unwrap().more);
    assert_eq!(documents.len(), 3);
    let (ended, documents) = ask(&mut session, r#"{"listCollections":1}"#, 4);
    assert!(!ended.unwrap().more);
    assert_eq!(documents.len(), 4);
    let (ended, documents) = ask(&mut session, r#"{"count":"orders"}"#, 500);
    assert!(!ended.unwrap().more);
    assert_eq!(documents, [doc! {"n": 5}]);

    let log = log.lock().unwrap();
    let kills: Vec<&Document> = log
        .requests
        .iter()
        .filter(|request| request.contains_key("killCursors"))
        .collect();
    assert_eq!(kills.len(), 1);
    assert_eq!(kills[0].get_str("killCursors").unwrap(), "orders.old");
    assert_eq!(
        kills[0].get_array("cursors").unwrap(),
        &vec![Bson::Int64(77)]
    );
    assert_eq!(kills[0].get_str("$db").unwrap(), "shop");
    assert!(!log.names().contains(&"getMore".to_owned()));
}

#[test]
fn a_command_error_keeps_code_and_message() {
    let (mut session, _) = session(Fake {
        answer: Box::new(|request| match request.keys().next().unwrap().as_str() {
            "count" => {
                doc! {"ok": 0.0, "code": 2, "codeName": "BadValue", "errmsg": "no such thing"}
            }
            "distinct" => {
                doc! {"ok": 0.0, "code": 50, "codeName": "MaxTimeMSExpired", "errmsg": "late"}
            }
            _ => doc! {"ok": 1.0, "authInfo": {"authenticatedUserPrivileges": []}},
        }),
        ..Fake::default()
    });
    assert_eq!(
        ask(&mut session, r#"{"count":"o"}"#, 500).0,
        Err(Failed::Database {
            code: "BadValue".into(),
            message: "no such thing".into()
        })
    );
    assert_eq!(
        ask(&mut session, r#"{"distinct":"o"}"#, 500).0,
        Err(Failed::Timeout)
    );
    assert!(privileges(&mut session).unwrap().contains_key("authInfo"));
}

/// Takes what is written and answers the same bytes whatever it was.
struct Canned(Cursor<Vec<u8>>);

impl Read for Canned {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        self.0.read(out)
    }
}

impl Write for Canned {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        Ok(data.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn a_message_longer_than_it_says_is_a_protocol_error() {
    let hello = mongo_script::message(1, &doc! {"ok": 1.0, "maxWireVersion": 25});
    let changed = |at: usize, word: i32| {
        let mut bytes = hello.clone();
        bytes[at..at + 4].copy_from_slice(&word.to_le_bytes());
        bytes
    };
    let length = hello.len() as i32;
    let of = |bytes: Vec<u8>| {
        let who = Login {
            user: USER.into(),
            database: "shop".into(),
        };
        let stream = Box::new(Canned(Cursor::new(bytes)));
        start(stream, &who, &mut || panic!("asked"), &Limits::default()).err()
    };
    for (bytes, expected) in [
        // Shorter than the message, so the document does not fit.
        (changed(0, length - 1), Failed::Protocol),
        (changed(0, 10), Failed::Protocol),
        (changed(0, -1), Failed::Protocol),
        (changed(0, 49 << 20), Failed::Protocol),
        // Longer than what follows.
        (changed(0, length + 1), Failed::Closed),
        (changed(8, 999), Failed::Protocol),
        (changed(12, 2012), Failed::Protocol),
        (changed(16, 2), Failed::Protocol),
        (changed(21, length), Failed::Protocol),
    ] {
        assert_eq!(of(bytes), Some(expected));
    }
    let old = mongo_script::message(1, &doc! {"ok": 1.0, "maxWireVersion": 5});
    assert!(matches!(of(old), Some(Failed::Unsupported(_))));
}

#[test]
fn the_password_is_prepared_and_a_longer_exchange_is_finished() {
    let (stream, _) = connect(Fake {
        mechanisms: vec!["SCRAM-SHA-256"],
        password: "IX",
        ..Fake::default()
    });
    let who = Login {
        user: USER.into(),
        database: "shop".into(),
    };
    // A soft hyphen is nothing to SASLprep.
    let typed = || Ok(Secret::new("I\u{ad}X".into()));
    assert!(start(stream, &who, &mut { typed }, &Limits::default()).is_ok());

    let (session, log, _) = login(Fake {
        unfinished: true,
        ..Fake::default()
    });
    assert!(session.is_ok(), "{:?}", session.err());
    let names = log.lock().unwrap().names();
    assert_eq!(names.iter().filter(|n| *n == "saslContinue").count(), 2);
}

#[test]
fn a_secondary_may_be_read() {
    let (mut session, log) = session(Fake::default());
    ask(&mut session, r#"{"count":"o"}"#, 500).0.unwrap();
    privileges(&mut session).unwrap();
    let log = log.lock().unwrap();
    let asked: Vec<&Document> = log
        .requests
        .iter()
        .filter(|request| {
            ["listCollections", "count", "connectionStatus"]
                .iter()
                .any(|name| request.contains_key(name))
        })
        .collect();
    assert_eq!(asked.len(), 3);
    for request in asked {
        assert_eq!(
            request.get_document("$readPreference").unwrap(),
            &doc! {"mode": "primaryPreferred"}
        );
    }
}

#[test]
fn only_a_missing_login_asks_for_the_password() {
    let (session, _, asked) = login(Fake {
        refusal: (18, "AuthenticationFailed"),
        ..Fake::default()
    });
    assert!(session.is_ok());
    assert_eq!(asked, 1);
    let (session, log, asked) = login(Fake {
        refusal: (13435, "NotPrimaryNoSecondaryOk"),
        ..Fake::default()
    });
    assert!(
        matches!(session, Err(Failed::Database { code, .. }) if code == "NotPrimaryNoSecondaryOk")
    );
    assert_eq!(asked, 0);
    assert!(!log
        .lock()
        .unwrap()
        .names()
        .contains(&"saslStart".to_owned()));
}

#[test]
fn a_server_cannot_make_yard_hold_much() {
    let who = Login {
        user: USER.into(),
        database: "shop".into(),
    };
    // Before the login no answer is large.
    let big = doc! {"ok": 1.0, "maxWireVersion": 25, "padding": "x".repeat(1 << 20)};
    let stream = Box::new(Canned(Cursor::new(mongo_script::message(1, &big))));
    let started = start(stream, &who, &mut || panic!("asked"), &Limits::default());
    assert!(matches!(started, Err(Failed::Protocol)));
    // Nor may a small message become a great many values.
    let (mut session, _) = session(Fake {
        answer: Box::new(|request| match request.keys().next().unwrap().as_str() {
            "count" => doc! {"ok": 1.0, "values": vec![Bson::Null; 2_000_001]},
            "distinct" => doc! {"ok": 1.0, "values": vec![Bson::Null; 100_000]},
            "dbStats" => doc! {"ok": 1.0, "text": "x".repeat(2 << 20)},
            _ => doc! {"ok": 1.0},
        }),
        ..Fake::default()
    });
    ask(&mut session, r#"{"distinct":"o"}"#, 500).0.unwrap();
    ask(&mut session, r#"{"dbStats":1}"#, 500).0.unwrap();
    assert!(matches!(
        ask(&mut session, r#"{"count":"o"}"#, 500).0,
        Err(Failed::Unsupported(_))
    ));
}

#[test]
fn the_servers_error_is_cut() {
    let (mut session, _) = session(Fake {
        answer: Box::new(|_| {
            doc! {"ok": 0.0, "codeName": "c".repeat(5000), "errmsg": "\u{e9}".repeat(5000)}
        }),
        ..Fake::default()
    });
    let Err(Failed::Database { code, message }) = ask(&mut session, r#"{"count":"o"}"#, 500).0
    else {
        panic!("not the database's error");
    };
    assert_eq!(message, "\u{e9}".repeat(2000));
    assert_eq!(code, "c".repeat(64));
}

#[test]
fn a_checksum_is_passed_over() {
    let mut hello = mongo_script::message(1, &doc! {"ok": 1.0, "maxWireVersion": 25});
    hello[16] = 1;
    hello.extend([0xab; 4]);
    let length = hello.len() as i32;
    hello[..4].copy_from_slice(&length.to_le_bytes());
    hello.extend(mongo_script::message(2, &doc! {"ok": 1.0}));
    let who = Login {
        user: USER.into(),
        database: "shop".into(),
    };
    let stream = Box::new(Canned(Cursor::new(hello)));
    assert!(start(stream, &who, &mut || panic!("asked"), &Limits::default()).is_ok());
}

/// Once switched on, a byte at a time and slowly.
struct Trickle(Box<Scripted>, Arc<AtomicBool>);

impl Read for Trickle {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        if !self.1.load(Ordering::Relaxed) {
            return self.0.read(out);
        }
        std::thread::sleep(Duration::from_millis(20));
        let most = out.len().min(1);
        self.0.read(&mut out[..most])
    }
}

impl Write for Trickle {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        self.0.write(data)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn a_server_that_trickles_is_left_in_time() {
    let (stream, _) = connect(Fake {
        open: true,
        answer: Box::new(|_| doc! {"ok": 1.0, "text": "x".repeat(1000)}),
        ..Fake::default()
    });
    let slow = Arc::new(AtomicBool::new(false));
    let who = Login {
        user: USER.into(),
        database: "shop".into(),
    };
    let stream = Box::new(Trickle(stream, slow.clone()));
    let mut session = start(stream, &who, &mut || panic!("asked"), &Limits::default())
        .unwrap_or_else(|f| panic!("{f:?}"));
    session.set_patience(Duration::from_millis(200));
    slow.store(true, Ordering::Relaxed);
    let started = Instant::now();
    assert_eq!(
        ask(&mut session, r#"{"count":"o"}"#, 500).0,
        Err(Failed::Timeout)
    );
    assert!(started.elapsed() < Duration::from_secs(3));
}
