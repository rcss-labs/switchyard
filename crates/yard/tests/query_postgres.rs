#[path = "support/pg_script.rs"]
mod pg_script;

use pg_script::{serve, Script};
use std::cell::Cell;
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};
use yard::query::postgres::{self, Refusal, Session};
use yard::query::{Ended, Failed, Go, Limits, Login, RowSink, Secret};

const PASSWORD: &str = "correct-horse-battery";

#[derive(Default)]
struct Rows {
    columns: Vec<Vec<String>>,
    rows: Vec<Vec<Option<String>>>,
    stop_after: Option<usize>,
}

impl RowSink for Rows {
    fn columns(&mut self, names: &[String]) {
        self.columns.push(names.to_vec());
    }
    fn row(&mut self, values: &[Option<&[u8]>]) -> Go {
        self.rows.push(
            values
                .iter()
                .map(|v| v.map(|v| String::from_utf8_lossy(v).into_owned()))
                .collect(),
        );
        if self.stop_after == Some(self.rows.len()) {
            Go::Stop
        } else {
            Go::More
        }
    }
    fn document(&mut self, _: &bson::Document) -> Go {
        panic!("not MongoDB")
    }
}

/// Logs in and says how often the password was asked for.
fn login(stream: UnixStream, verified_tls: bool) -> (Result<Session, Failed>, u32) {
    let asked = Cell::new(0);
    let mut ask = || {
        asked.set(asked.get() + 1);
        Ok(Secret::new(PASSWORD.into()))
    };
    let login = Login {
        user: "agent_ro".into(),
        database: "shop".into(),
    };
    let session = postgres::start(
        Box::new(stream),
        &login,
        &mut ask,
        verified_tls,
        &Limits {
            seconds: 7,
            rows: 500,
        },
    );
    (session, asked.get())
}

fn failure(session: Result<Session, Failed>) -> Failed {
    match session {
        Ok(_) => panic!("logged in"),
        Err(failed) => failed,
    }
}

fn holds(bytes: &[u8], part: &[u8]) -> bool {
    bytes.windows(part.len()).any(|w| w == part)
}

fn md5_hex(data: &[u8]) -> String {
    use md5::{Digest, Md5};
    Md5::digest(data)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// A server that lets the user in without a question and then plays `then`.
fn open(
    then: impl FnOnce(&mut Script) + Send + 'static,
) -> (Session, std::thread::JoinHandle<Vec<u8>>) {
    let (stream, server) = serve(|s| {
        s.startup();
        s.welcome();
        then(s);
    });
    (login(stream, false).0.unwrap(), server)
}

/// One statement against a server that plays `then` after the transaction has begun.
fn query(
    sink: &mut Rows,
    then: impl FnOnce(&mut Script) + Send + 'static,
) -> (Result<Ended, Failed>, Vec<u8>) {
    let (mut session, server) = open(|s| {
        s.begin();
        then(s);
    });
    let ended = postgres::read_only(&mut session, "SELECT id FROM orders", 2, sink);
    drop(session);
    (ended, server.join().unwrap())
}

#[test]
fn only_reading_words_pass() {
    for text in [
        "SELECT 1",
        "select\t1",
        "With a AS (SELECT 1) SELECT * FROM a",
        "VALUES (1)",
        "TABLE orders",
        "SHOW search_path",
        "EXPLAIN SELECT 1",
        "((SELECT 1) UNION (SELECT 2))",
        "\u{b}\u{c}\r\n SELECT(1)",
        "SELECT",
    ] {
        assert_eq!(postgres::reads(text), Ok(()), "{text:?}");
    }
    for word in [
        "DO", "COPY", "LOCK", "ANALYZE", "CALL", "SET", "COMMIT", "VACUUM", "NOTIFY", "insert",
        "SELECTX", "SELECT_", "SELECT$a",
    ] {
        assert_eq!(
            postgres::reads(&format!("{word} x")),
            Err(Refusal::Word(word.into())),
            "{word}"
        );
    }
    // White space that only Unicode knows is a letter to Postgres.
    for text in [
        "\u{a0}SELECT 1",
        "\u{feff}SELECT 1",
        "\u{2028}SELECT 1",
        "SELECT\u{a0}1",
        "\u{85}DO $$ $$",
        "",
        "  ",
        ";SELECT 1",
        "\"SELECT\" 1",
    ] {
        assert!(
            matches!(postgres::reads(text), Err(Refusal::Word(_))),
            "{text:?}"
        );
    }
    for text in [
        "/* SELECT 1",
        "/* a /* b */ SELECT 1",
        "/*/ SELECT 1",
        "SELECT 1\0",
    ] {
        assert!(
            matches!(postgres::reads(text), Err(Refusal::Invalid(_))),
            "{text:?}"
        );
    }
    // Nothing is sent for a refused text.
    let (mut session, server) = open(|_| {});
    let refused = postgres::read_only(&mut session, "DO $$ BEGIN END $$", 1, &mut Rows::default());
    assert_eq!(refused, Err(Failed::NotReading(Refusal::Word("DO".into()))));
    drop(session);
    let sent = server.join().unwrap();
    assert!(!holds(&sent, b"BEGIN") && !holds(&sent, b"DO $$"));
}

#[test]
fn a_word_behind_comments_is_found() {
    for text in [
        "-- why\nSELECT 1",
        "-- why\rSELECT 1",
        "/* a /* nested */ one */ SELECT 1",
        "(/**/(-- x\n SELECT 1))",
        "/***/SELECT 1",
    ] {
        assert_eq!(postgres::reads(text), Ok(()), "{text:?}");
    }
    assert_eq!(
        postgres::reads("/* SELECT */ DO $$ $$"),
        Err(Refusal::Word("DO".into()))
    );
    assert_eq!(
        postgres::reads("/* /* */ SELECT */ COPY t TO stdout"),
        Err(Refusal::Word("COPY".into()))
    );
    assert_eq!(
        postgres::reads("-- SELECT\nLOCK t"),
        Err(Refusal::Word("LOCK".into()))
    );
    assert_eq!(
        postgres::reads("-- SELECT 1"),
        Err(Refusal::Word(String::new()))
    );
}

#[test]
fn scram_logs_in_and_never_sends_the_password() {
    let (stream, server) = serve(|s| {
        let startup = s.startup();
        for part in [
            "user\0agent_ro\0",
            "database\0shop\0",
            "default_transaction_read_only\0on\0",
            "statement_timeout\x007000\0",
            "application_name\0switchyard\0",
            "client_encoding\0UTF8\0",
        ] {
            assert!(holds(&startup, part.as_bytes()), "{part:?}");
        }
        s.scram(PASSWORD, 4096);
        s.welcome();
    });
    let (session, asked) = login(stream, false);
    let session = session.unwrap();
    assert_eq!(asked, 1);
    let key = session.cancel_key().unwrap();
    assert_eq!((key.process_id, key.secret_key), (4321, 8765));
    drop(session);
    let sent = server.join().unwrap();
    assert!(!holds(&sent, PASSWORD.as_bytes()));
    assert!(!holds(&sent, md5_hex(PASSWORD.as_bytes()).as_bytes()));
}

#[test]
fn a_server_that_does_not_prove_itself_is_left() {
    // It signs with another password, as one that only pretends to know ours.
    let (stream, server) = serve(|s| {
        s.startup();
        s.scram("another", 4096);
        s.welcome();
    });
    assert_eq!(failure(login(stream, true).0), Failed::Protocol);
    server.join().unwrap();
    // It skips its proof.
    let (stream, server) = serve(|s| {
        s.startup();
        s.auth(10, b"SCRAM-SHA-256\0\0");
        s.expect(b'p');
        s.welcome();
    });
    assert_eq!(failure(login(stream, true).0), Failed::Protocol);
    server.join().unwrap();
}

#[test]
fn the_iteration_count_has_bounds() {
    for (iterations, verified_tls, passes) in [
        (0, true, false),
        (1, true, true),
        (100_001, true, false),
        // Without a certificate the other end may be anybody, who would ask for a cheap proof.
        (4095, false, false),
        (4096, false, true),
    ] {
        let (stream, server) = serve(move |s| {
            s.startup();
            s.auth(10, b"SCRAM-SHA-256\0\0");
            let first = s.expect(b'p');
            let first = String::from_utf8_lossy(&first);
            let nonce = first.split("r=").nth(1).unwrap();
            let answer = format!("r={nonce}x,s=c2FsdA==,i={iterations}");
            s.auth(11, answer.as_bytes());
        });
        let failed = failure(login(stream, verified_tls).0);
        let sent = server.join().unwrap();
        // A proof was sent only for a count that is in bounds.
        assert_eq!(holds(&sent, b",p="), passes, "{iterations}: {failed:?}");
        if !passes {
            assert_eq!(failed, Failed::Protocol, "{iterations}");
        }
    }
}

/// `code` 3 asks for the password itself, 5 for its MD5.
fn asks_for_password(code: u32, data: &'static [u8], answer: String) {
    let expected = format!("{answer}\0").into_bytes();
    let (stream, server) = serve(move |s| {
        s.startup();
        s.auth(code, data);
        assert_eq!(s.expect(b'p'), expected);
        s.welcome();
    });
    let (session, asked) = login(stream, true);
    session.unwrap();
    assert_eq!(asked, 1);
    server.join().unwrap();

    let (stream, server) = serve(move |s| {
        s.startup();
        s.auth(code, data);
    });
    let (session, asked) = login(stream, false);
    assert_eq!(failure(session), Failed::WantsClearPassword);
    assert_eq!(asked, 0);
    let sent = server.join().unwrap();
    // The startup message and not a byte after it.
    let startup = u32::from_be_bytes(sent[..4].try_into().unwrap());
    assert_eq!(sent.len(), startup as usize);
}

#[test]
fn a_clear_password_is_sent_only_inside_verified_tls() {
    asks_for_password(3, b"", PASSWORD.into());
}

#[test]
fn md5_likewise() {
    let inner = md5_hex(format!("{PASSWORD}agent_ro").as_bytes());
    let mut salted = inner.into_bytes();
    salted.extend(b"salt");
    asks_for_password(5, b"salt", format!("md5{}", md5_hex(&salted)));
}

#[test]
fn a_database_that_asks_nothing_is_never_asked_for_the_secret() {
    let (stream, server) = serve(|s| {
        s.startup();
        s.welcome();
    });
    let (session, asked) = login(stream, true);
    session.unwrap();
    assert_eq!(asked, 0);
    server.join().unwrap();
}

#[test]
fn a_method_that_yard_does_not_speak_is_said() {
    for code in [2, 7, 9] {
        let (stream, server) = serve(move |s| {
            s.startup();
            s.auth(code, b"");
        });
        let (session, asked) = login(stream, true);
        assert!(matches!(failure(session), Failed::Unsupported(_)));
        assert_eq!(asked, 0);
        server.join().unwrap();
    }
}

#[test]
fn a_wrong_password_is_refused_once() {
    for code in ["28P01", "28000"] {
        let (stream, server) = serve(move |s| {
            s.startup();
            s.auth(3, b"");
            s.expect(b'p');
            s.error(code, "password authentication failed");
        });
        let (session, asked) = login(stream, true);
        assert_eq!(failure(session), Failed::Refused);
        assert_eq!(asked, 1);
        let sent = server.join().unwrap();
        let attempts = sent
            .windows(PASSWORD.len())
            .filter(|w| *w == PASSWORD.as_bytes())
            .count();
        assert_eq!(attempts, 1);
    }
}

#[test]
fn another_error_at_the_login_keeps_code_and_message() {
    let (stream, server) = serve(|s| {
        s.startup();
        s.error("3D000", "database \"shop\" does not exist");
    });
    assert_eq!(
        failure(login(stream, false).0),
        Failed::Database {
            code: "3D000".into(),
            message: "database \"shop\" does not exist".into()
        }
    );
    server.join().unwrap();
}

#[test]
fn the_agents_text_goes_through_parse_only() {
    let text = "SELECT 'x'; DROP TABLE orders";
    let (mut session, server) = open(move |s| {
        s.begin();
        assert_eq!(s.extended().0, text);
        s.error(
            "42601",
            "cannot insert multiple commands into a prepared statement",
        );
        s.ready(b'E');
        s.end();
    });
    let ended = postgres::read_only(&mut session, text, 1, &mut Rows::default());
    assert!(matches!(ended, Err(Failed::Database { .. })));
    drop(session);
    let sent = server.join().unwrap();
    let times = sent
        .windows(text.len())
        .filter(|w| *w == text.as_bytes())
        .count();
    assert_eq!(times, 1);
}

#[test]
fn rows_are_asked_for_in_execute() {
    let mut sink = Rows::default();
    let (ended, _) = query(&mut sink, |s| {
        assert_eq!(s.extended().1, 2);
        s.parsed();
        s.row_description(&["id", "note"]);
        s.send(b'N', b"SNOTICE\0Mhello\0\0");
        s.data_row(&[Some("1"), None]);
        s.data_row(&[Some("2"), Some("")]);
        s.send(b's', &[]);
        s.ready(b'T');
        s.end();
    });
    assert_eq!(ended, Ok(Ended { more: true }));
    assert_eq!(sink.columns, [["id", "note"]]);
    assert_eq!(
        sink.rows,
        [
            [Some("1".to_string()), None],
            [Some("2".to_string()), Some(String::new())]
        ]
    );
}

#[test]
fn it_ends_with_rollback_and_terminate() {
    let mut sink = Rows::default();
    let (ended, sent) = query(&mut sink, |s| {
        s.extended();
        s.parsed();
        s.row_description(&["id"]);
        s.send(b'C', b"SELECT 0\0");
        s.ready(b'T');
        s.end();
    });
    assert_eq!(ended, Ok(Ended { more: false }));
    assert!(sent.ends_with(b"X\0\0\0\x04"));
}

#[test]
fn the_sink_can_stop() {
    let mut sink = Rows {
        stop_after: Some(1),
        ..Rows::default()
    };
    let (ended, _) = query(&mut sink, |s| {
        s.extended();
        s.parsed();
        s.row_description(&["id"]);
        s.data_row(&[Some("1")]);
        // No more of the answer: a client that reads on times out.
    });
    assert_eq!(ended, Ok(Ended { more: true }));
    assert_eq!(sink.rows.len(), 1);
}

#[test]
fn more_rows_than_were_asked_for_are_a_protocol_error() {
    let mut sink = Rows::default();
    let (ended, _) = query(&mut sink, |s| {
        s.extended();
        s.parsed();
        s.row_description(&["id"]);
        for _ in 0..3 {
            s.data_row(&[Some("1")]);
        }
    });
    assert_eq!(ended, Err(Failed::Protocol));
    assert_eq!(sink.rows.len(), 2);
}

#[test]
fn copy_is_ended() {
    for tag in [b'G', b'H', b'W'] {
        let (ended, _) = query(&mut Rows::default(), move |s| {
            s.extended();
            s.parsed();
            s.send(tag, &[0, 0, 0]);
        });
        assert_eq!(ended, Err(Failed::Copy));
    }
}

#[test]
fn a_statement_error_keeps_code_and_message() {
    let (ended, sent) = query(&mut Rows::default(), |s| {
        s.extended();
        s.parsed();
        s.row_description(&["id"]);
        s.data_row(&[Some("1")]);
        s.error("22012", "division by zero");
        s.ready(b'E');
        s.end();
    });
    assert_eq!(
        ended,
        Err(Failed::Database {
            code: "22012".into(),
            message: "division by zero".into()
        })
    );
    assert!(sent.ends_with(b"X\0\0\0\x04"));
}

#[test]
fn the_statement_timeout_is_a_timeout() {
    let (ended, _) = query(&mut Rows::default(), |s| {
        s.extended();
        s.error("57014", "canceling statement due to statement timeout");
        s.ready(b'E');
        s.end();
    });
    assert_eq!(ended, Err(Failed::Timeout));
}

#[test]
fn a_message_longer_than_it_says_is_a_protocol_error() {
    // A value that runs past its message.
    let (ended, _) = query(&mut Rows::default(), |s| {
        s.extended();
        s.parsed();
        s.row_description(&["id"]);
        s.send(b'D', &[0, 1, 0, 0, 0, 9, b'1']);
    });
    assert_eq!(ended, Err(Failed::Protocol));
    // Bytes after the last value.
    let (ended, _) = query(&mut Rows::default(), |s| {
        s.extended();
        s.parsed();
        s.row_description(&["id"]);
        s.send(b'D', &[0, 1, 0, 0, 0, 1, b'1', b'2']);
    });
    assert_eq!(ended, Err(Failed::Protocol));
    // A length over 64 MB, and one shorter than itself.
    for length in [64 * 1024 * 1024 + 5, 3, u32::MAX] {
        let (ended, _) = query(&mut Rows::default(), move |s| {
            s.extended();
            let mut head = vec![b'1'];
            head.extend(u32::to_be_bytes(length));
            s.raw(&head);
        });
        assert_eq!(ended, Err(Failed::Protocol), "{length}");
    }
}

#[test]
fn a_server_that_goes_silent_times_out() {
    let (ended, _) = query(&mut Rows::default(), |s| {
        s.extended();
        s.parsed();
    });
    assert_eq!(ended, Err(Failed::Timeout));
    let (stream, server) = serve(|s| {
        s.startup();
    });
    assert_eq!(failure(login(stream, false).0), Failed::Timeout);
    server.join().unwrap();
}

#[test]
fn our_own_statement_runs_in_the_same_transaction() {
    let (mut session, server) = open(|s| {
        s.begin();
        assert_eq!(s.extended(), ("SELECT rolsuper".to_string(), 0));
        s.parsed();
        s.row_description(&["rolsuper"]);
        s.data_row(&[Some("f")]);
        s.data_row(&[None]);
        s.send(b'C', b"SELECT 2\0");
        s.ready(b'T');
        // No second BEGIN.
        s.extended();
        s.parsed();
        s.row_description(&["id"]);
        s.send(b'C', b"SELECT 0\0");
        s.ready(b'T');
        s.end();
    });
    assert_eq!(
        postgres::fixed(&mut session, "SELECT rolsuper"),
        Ok(vec![vec![Some("f".to_string())], vec![None]])
    );
    let ended = postgres::read_only(&mut session, "SELECT 2", 1, &mut Rows::default());
    assert_eq!(ended, Ok(Ended { more: false }));
    // The connection was used up.
    assert_eq!(
        postgres::fixed(&mut session, "SELECT rolsuper"),
        Err(Failed::Closed)
    );
    server.join().unwrap();
}

#[test]
fn cancel_sends_the_request_on_a_connection_of_its_own() {
    let (stream, server) = serve(|s| {
        assert_eq!(s.startup(), [4, 210, 22, 46, 0, 0, 16, 225, 0, 0, 34, 61]);
    });
    let stream = Cell::new(Some(stream));
    let key = postgres::CancelKey {
        process_id: 4321,
        secret_key: 8765,
    };
    postgres::cancel(&key, &|| Ok(Box::new(stream.take().unwrap())));
    server.join().unwrap();
}

#[test]
fn explain_takes_only_a_reading_statement() {
    for text in [
        "EXPLAIN SELECT 1",
        "explain analyze SELECT 1",
        "EXPLAIN ANALYSE VERBOSE WITH a AS (SELECT 1) SELECT * FROM a",
        "EXPLAIN VERBOSE VALUES (1)",
        "EXPLAIN /* x */ ANALYZE -- y\n TABLE orders",
        "EXPLAIN (SELECT 1)",
        "EXPLAIN ((SELECT 1) UNION (SELECT 2))",
        "EXPLAIN (ANALYZE, BUFFERS) (SELECT 1)",
        "EXPLAIN (/* x */ ANALYZE true, FORMAT 'json', COSTS off) SELECT 1",
        "EXPLAIN ANALYZE (SELECT 1)",
        "EXPLAIN (VALUES (1))",
    ] {
        assert_eq!(postgres::reads(text), Ok(()), "{text:?}");
    }
    for (text, word) in [
        ("EXPLAIN ANALYZE CREATE TABLE x AS SELECT 1", "CREATE"),
        ("EXPLAIN (ANALYZE) CREATE TABLE x AS SELECT 1", "CREATE"),
        (
            "EXPLAIN /*(*/ (ANALYZE) /*)*/ CREATE TABLE x AS SELECT 1",
            "CREATE",
        ),
        ("EXPLAIN (ANALYZE) (ANALYZE) SELECT 1", "ANALYZE"),
        ("EXPLAIN EXECUTE x", "EXECUTE"),
        ("EXPLAIN DECLARE c CURSOR FOR SELECT 1", "DECLARE"),
        ("EXPLAIN ANALYZE REFRESH MATERIALIZED VIEW v", "REFRESH"),
        ("EXPLAIN SHOW all", "SHOW"),
        ("EXPLAIN", ""),
        ("EXPLAIN (ANALYZE)", ""),
        ("EXPLAIN (values) CREATE TABLE x AS SELECT 1", "CREATE"),
    ] {
        assert_eq!(
            postgres::reads(text),
            Err(Refusal::Word(word.into())),
            "{text:?}"
        );
    }
    // `SELECT … INTO` makes a table, and `EXPLAIN ANALYZE` runs it even read only.
    for text in [
        "EXPLAIN ANALYZE SELECT 1 INTO x",
        "EXPLAIN ANALYZE WITH w AS (SELECT 1) SELECT * InTo x FROM w",
        "EXPLAIN ANALYZE SELECT 1INTO x",
        "EXPLAIN ANALYZE SELECT 1e1INTO x",
        "EXPLAIN ANALYZE SELECT 0x1fINTO x",
        "EXPLAIN (ANALYZE, FORMAT $$json$$) SELECT 1",
        "EXPLAIN (ANALYZE, (x)) SELECT 1",
        "EXPLAIN (ANALYZE, FORMAT 'a)' ) SELECT 1",
        "EXPLAIN (ANALYZE",
    ] {
        assert!(
            matches!(postgres::reads(text), Err(Refusal::Invalid(_))),
            "{text:?}"
        );
    }
}

#[test]
fn an_error_is_cut() {
    let long = "x".repeat(5000);
    let (ended, _) = query(&mut Rows::default(), move |s| {
        s.extended();
        s.error(&long, &long);
        s.ready(b'E');
    });
    let Err(Failed::Database { code, message }) = ended else {
        panic!("{ended:?}");
    };
    assert_eq!((code.len(), message.len()), (5, 2000));
}

#[test]
fn no_seconds_is_not_no_timeout() {
    let (stream, server) = serve(|s| {
        assert!(holds(&s.startup(), b"statement_timeout\x001000\0"));
        s.welcome();
    });
    let login = Login {
        user: "agent_ro".into(),
        database: "shop".into(),
    };
    let limits = Limits {
        seconds: 0,
        rows: 1,
    };
    let mut ask = || Err(Failed::NoSecret);
    postgres::start(Box::new(stream), &login, &mut ask, false, &limits).unwrap();
    server.join().unwrap();
}

#[test]
fn without_our_transaction_nothing_of_the_agents_is_sent() {
    for refused in [true, false] {
        let (mut session, server) = open(move |s| {
            s.expect(b'Q');
            if refused {
                s.error("42501", "no");
                s.ready(b'I');
            } else {
                s.send(b'C', b"BEGIN\0");
                s.ready(b'I');
            }
        });
        let ended = postgres::read_only(&mut session, "SELECT agents", 1, &mut Rows::default());
        assert!(ended.is_err(), "{ended:?}");
        drop(session);
        assert!(!holds(&server.join().unwrap(), b"SELECT agents"));
    }
}

#[test]
fn an_answer_outside_our_transaction_is_a_protocol_error() {
    for status in [b'I', b'E'] {
        let (ended, _) = query(&mut Rows::default(), move |s| {
            s.extended();
            s.parsed();
            s.row_description(&["id"]);
            s.send(b'C', b"SELECT 0\0");
            s.ready(status);
        });
        assert_eq!(ended, Err(Failed::Protocol));
    }
}

#[test]
fn a_fatal_error_is_said_though_the_server_leaves() {
    let fatal = Err(Failed::Database {
        code: "57P01".into(),
        message: "terminating connection".into(),
    });
    let (ended, _) = query(&mut Rows::default(), |s| {
        s.extended();
        s.error("57P01", "terminating connection");
        s.close();
    });
    assert_eq!(ended, fatal);
    // It left before the statement could be written.
    let (gone, left) = std::sync::mpsc::channel();
    let (mut session, server) = open(move |s| {
        s.begin();
        s.extended();
        s.parsed();
        s.row_description(&["id"]);
        s.send(b'C', b"SELECT 0\0");
        s.ready(b'T');
        s.error("57P01", "terminating connection");
        s.close();
        gone.send(()).unwrap();
    });
    postgres::fixed(&mut session, "SELECT 2").unwrap();
    left.recv().unwrap();
    let ended = postgres::read_only(&mut session, "SELECT 1", 1, &mut Rows::default());
    assert_eq!(ended, fatal);
    server.join().unwrap();
}

#[test]
fn a_server_that_trickles_is_left_in_time() {
    let (mut session, server) = open(|s| {
        s.begin();
        s.extended();
        s.trickle();
    });
    session.set_patience(Duration::from_millis(200));
    let started = Instant::now();
    let ended = postgres::read_only(&mut session, "SELECT 1", 1, &mut Rows::default());
    assert_eq!(ended, Err(Failed::Timeout));
    assert!(started.elapsed() < Duration::from_secs(3));
    server.join().unwrap();
}

#[test]
fn a_complete_answer_is_not_held_back() {
    for trickles in [true, false] {
        let mut sink = Rows::default();
        let started = Instant::now();
        let (ended, _) = query(&mut sink, move |s| {
            s.extended();
            s.parsed();
            s.row_description(&["id"]);
            s.data_row(&[Some("1")]);
            s.send(b'C', b"SELECT 1\0");
            // No `ReadyForQuery`.
            if trickles {
                s.trickle();
            }
        });
        assert_eq!(ended, Ok(Ended { more: false }));
        assert!(started.elapsed() < Duration::from_secs(4));
    }
}
