//! Postgres over any [`Stream`]: the login, and one statement inside a read-only transaction.
//!
//! The messages are read and written here, so that every length from the server is checked and
//! our buffers that hold the password are wiped. `postgres-protocol` does SCRAM and MD5 and
//! wipes nothing: SCRAM's prepared copy of the password, the salted password and the keys made
//! of it, and the states of its hashes stay in freed memory, as do TLS's buffers below this file.

use super::transport::Stream;
pub use super::Refusal;
use super::{AskSecret, Ended, Failed, Go, Limits, Login, RowSink, Secret};
use postgres_protocol::authentication::md5_hash;
use postgres_protocol::authentication::sasl::{ChannelBinding, ScramSha256, SCRAM_SHA_256};
use std::io::{self, ErrorKind};
use std::time::{Duration, Instant};
use zeroize::{Zeroize, Zeroizing};

/// The most that one message of an answer may hold.
const MAX_MESSAGE: usize = 64 * 1024 * 1024;
/// The most that one message of the login may hold.
const MAX_LOGIN_MESSAGE: usize = 64 * 1024;
/// The most that the answer to a statement of ours may hold, as it is kept whole.
const MAX_FIXED_ANSWER: usize = 16 * 1024 * 1024;
/// How long the login may take, counted again after the secret was asked for.
const LOGIN_TIME: Duration = Duration::from_secs(30);
/// What the server gets on top of the statement's limit to say that it stopped, and to end.
const GRACE: Duration = Duration::from_secs(5);
/// How long the server's last words are waited for once the answer is had.
const LAST_WAIT: Duration = Duration::from_secs(1);
/// The most that is kept of an error's code and message: a server quotes a bad value whole.
const MOST_CODE: usize = 5;
const MOST_MESSAGE: usize = 2000;
/// RFC 7677's least iteration count, asked of a server whose certificate is not verified: it
/// could be anybody, and a cheap proof is a cheap guess at the password.
const LEAST_UNVERIFIED_ITERATIONS: u32 = 4096;
const MOST_ITERATIONS: u32 = 100_000;

const PROTOCOL_3: u32 = 3 << 16;
const CANCEL_REQUEST: u32 = 80_877_102;

/// A logged-in connection.
pub struct Session {
    /// `None` once the connection is used up or broken.
    wire: Option<Wire>,
    key: Option<CancelKey>,
    patience: Duration,
    /// Our read-only transaction is open.
    begun: bool,
}

impl Session {
    /// What a `CancelRequest` for this connection needs, if the server gave it.
    pub fn cancel_key(&self) -> Option<CancelKey> {
        self.key
    }

    /// How long a statement may take here, instead of its limit and a few seconds more.
    pub fn set_patience(&mut self, patience: Duration) {
        self.patience = patience;
    }
}

/// The server's `BackendKeyData`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct CancelKey {
    pub process_id: i32,
    pub secret_key: i32,
}

/// Logs in. MD5 and a clear password are sent only with `verified_tls`.
pub fn start(
    stream: Box<dyn Stream>,
    login: &Login,
    ask: AskSecret,
    verified_tls: bool,
    limits: &Limits,
) -> Result<Session, Failed> {
    if login.user.contains('\0') || login.database.contains('\0') {
        return Err(Failed::Unsupported(
            "a user or database name with a zero byte",
        ));
    }
    let mut wire = Wire {
        stream,
        deadline: Instant::now() + LOGIN_TIME,
    };
    // 0 would be no timeout at all.
    let seconds = u64::from(limits.seconds.max(1));
    let timeout = (seconds * 1000).to_string();
    let mut startup = PROTOCOL_3.to_be_bytes().to_vec();
    for (name, value) in [
        ("user", login.user.as_str()),
        ("database", &login.database),
        ("default_transaction_read_only", "on"),
        ("statement_timeout", &timeout),
        ("application_name", "switchyard"),
        ("client_encoding", "UTF8"),
    ] {
        for text in [name, value] {
            startup.extend(text.as_bytes());
            startup.push(0);
        }
    }
    startup.push(0);
    wire.send(None, &startup)?;
    authenticate(&mut wire, login, ask, verified_tls)?;
    let mut key = None;
    loop {
        let (tag, body) = wire.receive(MAX_LOGIN_MESSAGE)?;
        match tag {
            b'K' => {
                let mut body = Body(&body);
                key = Some(CancelKey {
                    process_id: body.i32()?,
                    secret_key: body.i32()?,
                });
                body.end()?;
            }
            b'Z' => break,
            b'E' => return Err(login_error(&body)),
            _ => return Err(Failed::Protocol),
        }
    }
    Ok(Session {
        wire: Some(wire),
        key,
        patience: Duration::from_secs(seconds) + GRACE,
        begun: false,
    })
}

/// Everything up to `AuthenticationOk`. A server gets one answer, and after SCRAM it has to
/// prove that it knows the password too.
fn authenticate(
    wire: &mut Wire,
    login: &Login,
    ask: AskSecret,
    verified_tls: bool,
) -> Result<(), Failed> {
    let mut answered = false;
    loop {
        let (code, data) = wire.authentication()?;
        match code {
            0 => return Ok(()),
            3 | 5 if !answered => {
                let salt: Option<[u8; 4]> = match code {
                    5 => Some(data[..].try_into().map_err(|_| Failed::Protocol)?),
                    _ => None,
                };
                if !verified_tls {
                    return Err(Failed::WantsClearPassword);
                }
                let secret = wire.ask(ask)?;
                let password = secret.expose().as_bytes();
                if password.contains(&0) {
                    return Err(Failed::Unsupported("a password with a zero byte"));
                }
                let hashed = salt
                    .map(|salt| Zeroizing::new(md5_hash(login.user.as_bytes(), password, salt)));
                let answer = hashed.as_ref().map_or(password, |h| h.as_bytes());
                let mut body = Zeroizing::new(Vec::with_capacity(answer.len() + 1));
                body.extend_from_slice(answer);
                body.push(0);
                wire.send(Some(b'p'), &body)?;
            }
            10 if !answered => {
                if !data
                    .split(|&b| b == 0)
                    .any(|name| name == SCRAM_SHA_256.as_bytes())
                {
                    return Err(Failed::Unsupported("a SASL login other than SCRAM-SHA-256"));
                }
                scram(wire, ask, verified_tls)?;
            }
            2 | 6 | 7 | 9 => {
                return Err(Failed::Unsupported("a login by Kerberos, GSSAPI or SSPI"))
            }
            _ => return Err(Failed::Protocol),
        }
        answered = true;
    }
}

fn scram(wire: &mut Wire, ask: AskSecret, verified_tls: bool) -> Result<(), Failed> {
    let secret = wire.ask(ask)?;
    let mut scram = ScramSha256::new(secret.expose().as_bytes(), ChannelBinding::unsupported());
    drop(secret);
    let first = scram.message();
    let mut body = SCRAM_SHA_256.as_bytes().to_vec();
    body.push(0);
    body.extend((first.len() as u32).to_be_bytes());
    body.extend(first);
    wire.send(Some(b'p'), &body)?;

    let (11, challenge) = wire.authentication()? else {
        return Err(Failed::Protocol);
    };
    let iterations: u32 = std::str::from_utf8(&challenge)
        .ok()
        .and_then(|text| text.split(',').find_map(|part| part.strip_prefix("i=")))
        .and_then(|count| count.parse().ok())
        .ok_or(Failed::Protocol)?;
    let least = if verified_tls {
        1
    } else {
        LEAST_UNVERIFIED_ITERATIONS
    };
    if !(least..=MOST_ITERATIONS).contains(&iterations) {
        return Err(Failed::Protocol);
    }
    scram.update(&challenge).map_err(|_| Failed::Protocol)?;
    wire.send(Some(b'p'), scram.message())?;

    let (12, proof) = wire.authentication()? else {
        return Err(Failed::Protocol);
    };
    scram.finish(&proof).map_err(|_| Failed::Protocol)
}

/// Whether the first word of a statement, after white space, comments and `(`, is `SELECT`,
/// `WITH`, `VALUES`, `TABLE`, `SHOW` or `EXPLAIN`, and whether an `EXPLAIN` explains one of the
/// first four. [`read_only`] calls it before a byte is sent.
///
/// White space and comments are what PostgreSQL's scanner takes as such, and nothing else: any
/// other character, such as a no-break space, is part of a word to it and so to us.
pub fn reads(statement: &str) -> Result<(), Refusal> {
    if statement.contains('\0') {
        return Err(unclear("The statement has a zero byte."));
    }
    let start = blank(statement, 0, true)?;
    let first = word(statement, start);
    if first.eq_ignore_ascii_case("EXPLAIN") {
        explains(statement, start + first.len())
    } else if is_one_of(first, &["SELECT", "WITH", "VALUES", "TABLE", "SHOW"]) {
        Ok(())
    } else {
        Err(not_reading(first))
    }
}

/// What follows `EXPLAIN`: with `ANALYZE` it runs, and `CREATE TABLE … AS` and `SELECT … INTO`
/// make their table even in a read-only transaction.
fn explains(text: &str, mut at: usize) -> Result<(), Refusal> {
    // Looked for as a word anywhere, strings and comments too: over-refusing is cheaper than
    // reading them as PostgreSQL does. With a number in front, as PostgreSQL 14 reads `1e1INTO`.
    let into = |part: &str| {
        let part = part.to_ascii_uppercase();
        part == "INTO" || (part.starts_with(|c: char| c.is_ascii_digit()) && part.ends_with("INTO"))
    };
    if text[at..]
        .split(|c: char| c.is_ascii() && !is_word(c as u8))
        .any(into)
    {
        return Err(unclear(
            "yard query only reads: EXPLAIN with INTO would make a table.",
        ));
    }
    at = blank(text, at, false)?;
    if text[at..].starts_with('(') && !holds_a_statement(text, at + 1)? {
        at = after_options(text, at + 1)?;
    } else {
        loop {
            let option = word(text, at);
            if !is_one_of(option, &["ANALYZE", "ANALYSE", "VERBOSE"]) {
                break;
            }
            at = blank(text, at + option.len(), false)?;
        }
    }
    let explained = word(text, blank(text, at, true)?);
    if is_one_of(explained, &["SELECT", "WITH", "VALUES", "TABLE"]) {
        Ok(())
    } else {
        Err(not_reading(explained))
    }
}

/// Whether the bracket that was opened before `at` is around a statement, and not around the
/// options of an `EXPLAIN`.
fn holds_a_statement(text: &str, at: usize) -> Result<bool, Refusal> {
    let at = blank(text, at, true)?;
    let first = word(text, at);
    Ok(if first.eq_ignore_ascii_case("VALUES") {
        text[blank(text, at + first.len(), false)?..].starts_with('(')
    } else {
        is_one_of(first, &["SELECT", "WITH", "TABLE"])
    })
}

/// The place after the `)` of a list of options: words, commas, comments and plain quoted words.
fn after_options(text: &str, mut at: usize) -> Result<usize, Refusal> {
    let not_read = || unclear("yard query cannot read these options of EXPLAIN.");
    loop {
        at = blank(text, at, false)?;
        match text.as_bytes().get(at) {
            Some(b')') => return Ok(at + 1),
            Some(b',') => at += 1,
            Some(b'\'') => {
                let quoted = &text[at + 1..];
                let end = quoted.find('\'').ok_or_else(not_read)?;
                if !quoted[..end].bytes().all(of_option) {
                    return Err(not_read());
                }
                at += end + 2;
            }
            Some(&b) if of_option(b) => at += 1,
            _ => return Err(not_read()),
        }
    }
}

/// A byte of an option's name or value. No `$`, which would start a string.
fn of_option(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// The place after the white space and comments at `at`, and after `(` if asked to.
fn blank(text: &str, mut at: usize, brackets: bool) -> Result<usize, Refusal> {
    let bytes = text.as_bytes();
    loop {
        match &bytes[at..] {
            [b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c, ..] => at += 1,
            [b'(', ..] if brackets => at += 1,
            [b'-', b'-', ..] => {
                while bytes.get(at).is_some_and(|&b| b != b'\n' && b != b'\r') {
                    at += 1;
                }
            }
            [b'/', b'*', ..] => {
                let mut depth = 0u32;
                loop {
                    match &bytes[at..] {
                        [b'/', b'*', ..] => (depth, at) = (depth + 1, at + 2),
                        [b'*', b'/', ..] => (depth, at) = (depth - 1, at + 2),
                        [_, ..] => at += 1,
                        [] => return Err(unclear("The statement has an unclosed comment.")),
                    }
                    if depth == 0 {
                        break;
                    }
                }
            }
            _ => return Ok(at),
        }
    }
}

/// A byte of a word of ASCII, or of any other character: PostgreSQL takes those as letters.
fn is_word(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'$' || !byte.is_ascii()
}

/// The word at `at`; empty when there is none.
fn word(text: &str, at: usize) -> &str {
    let rest = &text[at..];
    let end = rest.bytes().position(|b| !is_word(b)).unwrap_or(rest.len());
    &rest[..end]
}

fn is_one_of(word: &str, words: &[&str]) -> bool {
    words.iter().any(|w| word.eq_ignore_ascii_case(w))
}

fn unclear(sentence: &str) -> Refusal {
    Refusal::Invalid(sentence.into())
}

fn not_reading(word: &str) -> Refusal {
    Refusal::Word(word.chars().take(32).collect())
}

/// Runs the agent's statement, at most `rows` rows of it, and ends the connection's use.
pub fn read_only(
    session: &mut Session,
    statement: &str,
    rows: u32,
    sink: &mut dyn RowSink,
) -> Result<Ended, Failed> {
    reads(statement).map_err(Failed::NotReading)?;
    // No row count means "all of them" to Postgres.
    let answer = session.run(statement, rows.clamp(1, i32::MAX as u32), sink)?;
    let Some(mut wire) = session.wire.take() else {
        return Err(Failed::Closed);
    };
    // The rest of a stopped answer is not read.
    wire.end();
    match answer {
        Answer::Stopped => Ok(Ended { more: true }),
        Answer::Complete { more, .. } => Ok(Ended { more }),
        Answer::Error(failed) => Err(failed),
    }
}

/// Opens the read-only transaction, if it is not open yet. [`read_only`] and [`fixed`] do it by
/// themselves; alone it tells a transaction that is refused from a statement that is.
pub fn begin(session: &mut Session) -> Result<(), Failed> {
    if session.begun {
        return Ok(());
    }
    let mut wire = session.wire.take().ok_or(Failed::Closed)?;
    wire.deadline = Instant::now() + session.patience;
    wire.transaction()?;
    session.begun = true;
    session.wire = Some(wire);
    Ok(())
}

/// A statement of ours inside the same read-only transaction, before the agent's text.
/// `&'static str`, so that no text of an agent can reach it.
pub fn fixed(
    session: &mut Session,
    statement: &'static str,
) -> Result<Vec<Vec<Option<String>>>, Failed> {
    let mut kept = Kept::default();
    match session.run(statement, 0, &mut kept)? {
        Answer::Complete {
            unsettled: None, ..
        } => Ok(kept.rows),
        // What is not known to be in our transaction is not used for another statement.
        Answer::Complete {
            unsettled: Some(failed),
            ..
        } => {
            session.wire = None;
            Err(failed)
        }
        Answer::Stopped => {
            session.wire = None;
            Err(Failed::Protocol)
        }
        Answer::Error(failed) => {
            if let Some(mut wire) = session.wire.take() {
                wire.end();
            }
            Err(failed)
        }
    }
}

/// Asks the server, on a second connection, to stop the running statement.
pub fn cancel(target: &CancelKey, connect: &dyn Fn() -> Result<Box<dyn Stream>, Failed>) {
    let Ok(stream) = connect() else {
        return;
    };
    let mut wire = Wire {
        stream,
        deadline: Instant::now() + GRACE,
    };
    let mut request = CANCEL_REQUEST.to_be_bytes().to_vec();
    request.extend(target.process_id.to_be_bytes());
    request.extend(target.secret_key.to_be_bytes());
    if wire.send(None, &request).is_ok() {
        // The server says nothing and closes once it has read the request.
        let _ = wire.fill(&mut [0]);
    }
}

/// How the server answered a statement.
enum Answer {
    Complete {
        more: bool,
        /// Why the `ReadyForQuery` after the whole answer did not come.
        unsettled: Option<Failed>,
    },
    /// The sink had enough; the rest is still on its way.
    Stopped,
    /// The statement's error; the connection can still be ended properly.
    Error(Failed),
}

impl Session {
    /// One statement through the extended protocol, inside our transaction. An `Err` leaves
    /// the connection closed.
    fn run(
        &mut self,
        statement: &str,
        rows: u32,
        sink: &mut dyn RowSink,
    ) -> Result<Answer, Failed> {
        let mut wire = self.wire.take().ok_or(Failed::Closed)?;
        wire.deadline = Instant::now() + self.patience;
        if !self.begun {
            wire.transaction()?;
            self.begun = true;
        }
        let answer = wire.extended(statement, rows, sink)?;
        self.wire = Some(wire);
        Ok(answer)
    }
}

/// The rows of a statement of ours, up to a size.
#[derive(Default)]
struct Kept {
    rows: Vec<Vec<Option<String>>>,
    size: usize,
}

impl RowSink for Kept {
    fn columns(&mut self, _names: &[String]) {}

    fn row(&mut self, values: &[Option<&[u8]>]) -> Go {
        self.size += values
            .iter()
            .map(|v| v.map_or(0, <[u8]>::len) + 32)
            .sum::<usize>();
        if self.size > MAX_FIXED_ANSWER {
            return Go::Stop;
        }
        let text = |v: &Option<&[u8]>| v.map(|v| String::from_utf8_lossy(v).into_owned());
        self.rows.push(values.iter().map(text).collect());
        Go::More
    }

    fn document(&mut self, _document: &bson::Document) -> Go {
        Go::Stop
    }
}

struct Wire {
    stream: Box<dyn Stream>,
    /// The stream times out when the server says nothing; this one ends a server that says a
    /// little now and then.
    deadline: Instant,
}

fn broken(error: &io::Error) -> Failed {
    match error.kind() {
        ErrorKind::WouldBlock | ErrorKind::TimedOut => Failed::Timeout,
        _ => Failed::Closed,
    }
}

impl Wire {
    /// One message, in one buffer that is wiped after it was written.
    fn send(&mut self, tag: Option<u8>, body: &[u8]) -> Result<(), Failed> {
        let mut message = Vec::with_capacity(body.len() + 5);
        append(&mut message, tag, body)?;
        self.write(&mut message)
    }

    fn write(&mut self, bytes: &mut Vec<u8>) -> Result<(), Failed> {
        let written = self
            .stream
            .write_all(bytes)
            .and_then(|()| self.stream.flush());
        bytes.zeroize();
        written.map_err(|e| broken(&e))
    }

    fn fill(&mut self, mut buffer: &mut [u8]) -> Result<(), Failed> {
        while !buffer.is_empty() {
            if Instant::now() > self.deadline {
                return Err(Failed::Timeout);
            }
            match self.stream.read(buffer) {
                Ok(0) => return Err(Failed::Closed),
                Ok(read) => buffer = &mut buffer[read..],
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) => return Err(broken(&e)),
            }
        }
        Ok(())
    }

    /// The next message that means something here: notices, parameters and notifications are
    /// dropped. Memory is taken as the body arrives, not as its length announces.
    fn receive(&mut self, most: usize) -> Result<(u8, Vec<u8>), Failed> {
        loop {
            let mut head = [0; 5];
            self.fill(&mut head)?;
            let [tag, length @ ..] = head;
            let length = u32::from_be_bytes(length) as usize;
            if !(4..=most + 4).contains(&length) {
                return Err(Failed::Protocol);
            }
            let mut left = length - 4;
            let mut body = Vec::new();
            while left > 0 {
                let step = left.min(64 * 1024);
                let have = body.len();
                body.resize(have + step, 0);
                self.fill(&mut body[have..])?;
                left -= step;
            }
            if !matches!(tag, b'N' | b'S' | b'A') {
                return Ok((tag, body));
            }
        }
    }

    /// The next message of the login, which has to be an authentication request.
    fn authentication(&mut self) -> Result<(u32, Vec<u8>), Failed> {
        let (tag, mut body) = self.receive(MAX_LOGIN_MESSAGE)?;
        match tag {
            b'R' if body.len() >= 4 => {
                let data = body.split_off(4);
                let code = body.try_into().map_err(|_| Failed::Protocol)?;
                Ok((u32::from_be_bytes(code), data))
            }
            b'E' => Err(login_error(&body)),
            _ => Err(Failed::Protocol),
        }
    }

    fn ask(&mut self, ask: AskSecret) -> Result<Secret, Failed> {
        let secret = ask()?;
        self.deadline = Instant::now() + LOGIN_TIME;
        Ok(secret)
    }

    fn transaction(&mut self) -> Result<(), Failed> {
        self.own("BEGIN READ ONLY\0")?;
        // With a query run, the transaction can no longer be switched to writing.
        self.own("SELECT 1\0")
    }

    /// `BEGIN` or `SELECT 1` of ours, through the simple protocol.
    fn own(&mut self, statement: &'static str) -> Result<(), Failed> {
        self.send(Some(b'Q'), statement.as_bytes())?;
        let mut failed = None;
        loop {
            let (tag, body) = self
                .receive(MAX_LOGIN_MESSAGE)
                .map_err(|broken| failed.take().unwrap_or(broken))?;
            match tag {
                b'T' | b'D' | b'C' => {}
                b'E' => failed = Some(statement_error(&body)?),
                b'Z' => {
                    return match failed {
                        Some(failed) => Err(failed),
                        None if body == b"T" => Ok(()),
                        None => Err(Failed::Protocol),
                    }
                }
                _ => return Err(Failed::Protocol),
            }
        }
    }

    /// `Parse`, `Bind`, `Describe`, `Execute` and `Sync`: Postgres takes one statement in a
    /// `Parse`, and sends no more rows than `Execute` asks for (0: all).
    fn extended(
        &mut self,
        statement: &str,
        rows: u32,
        sink: &mut dyn RowSink,
    ) -> Result<Answer, Failed> {
        let mut parse = Vec::with_capacity(statement.len() + 4);
        parse.push(0);
        parse.extend(statement.as_bytes());
        parse.extend([0, 0, 0]);
        let mut execute = vec![0];
        execute.extend(rows.to_be_bytes());
        let mut messages = Vec::new();
        for (tag, body) in [
            (b'P', &parse[..]),
            (b'B', &[0; 8]),
            (b'D', b"P\0"),
            (b'E', &execute),
            (b'S', b""),
        ] {
            append(&mut messages, Some(tag), body)?;
        }
        if let Err(broken) = self.write(&mut messages) {
            // A server that has left may have said why.
            return match self.receive(MAX_LOGIN_MESSAGE) {
                Ok((b'E', body)) => Ok(Answer::Error(statement_error(&body)?)),
                _ => Err(broken),
            };
        }

        #[derive(PartialEq)]
        enum Next {
            Parsed,
            Bound,
            Described,
            Rows,
            Ready,
        }
        let mut next = Next::Parsed;
        let mut columns = 0;
        let mut seen = 0u32;
        let mut more = false;
        let mut failed = None;
        loop {
            let (tag, body) = match self.receive(MAX_MESSAGE) {
                Ok(message) => message,
                // An answer or an error that is had is not lost with the connection.
                Err(broken @ (Failed::Closed | Failed::Timeout)) => {
                    return match failed {
                        Some(failed) => Ok(Answer::Error(failed)),
                        None if next == Next::Ready => Ok(Answer::Complete {
                            more,
                            unsettled: Some(broken),
                        }),
                        None => Err(broken),
                    }
                }
                Err(other) => return Err(other),
            };
            match tag {
                b'1' if next == Next::Parsed => next = Next::Bound,
                b'2' if next == Next::Bound => next = Next::Described,
                b'T' if next == Next::Described => {
                    let names = names(&body)?;
                    columns = names.len();
                    sink.columns(&names);
                    next = Next::Rows;
                }
                b'n' if next == Next::Described => {
                    sink.columns(&[]);
                    next = Next::Rows;
                }
                b'D' if next == Next::Rows => {
                    seen = seen.saturating_add(1);
                    let values = values(&body)?;
                    if values.len() != columns || (rows > 0 && seen > rows) {
                        return Err(Failed::Protocol);
                    }
                    if sink.row(&values) == Go::Stop {
                        return Ok(Answer::Stopped);
                    }
                }
                b'C' | b's' | b'I' if next == Next::Rows => {
                    more = tag == b's';
                    next = Next::Ready;
                    self.last_words();
                }
                b'G' | b'H' | b'W' => return Err(Failed::Copy),
                b'E' if failed.is_none() => {
                    failed = Some(statement_error(&body)?);
                    next = Next::Ready;
                    self.last_words();
                }
                b'Z' if next == Next::Ready => {
                    return match failed {
                        Some(failed) => Ok(Answer::Error(failed)),
                        None if body == b"T" => Ok(Answer::Complete {
                            more,
                            unsettled: None,
                        }),
                        None => Err(Failed::Protocol),
                    }
                }
                _ => return Err(Failed::Protocol),
            }
        }
    }

    fn last_words(&mut self) {
        self.deadline = self.deadline.min(Instant::now() + LAST_WAIT);
    }

    /// `ROLLBACK` and `Terminate`. Nothing is waited for: the answer is had already, and the
    /// end of the connection rolls back too.
    fn end(&mut self) {
        if self.send(Some(b'Q'), b"ROLLBACK\0").is_ok() {
            let _ = self.send(Some(b'X'), b"");
        }
    }
}

/// Appends a message; the length counts itself and the body.
fn append(to: &mut Vec<u8>, tag: Option<u8>, body: &[u8]) -> Result<(), Failed> {
    let length = i32::try_from(body.len() + 4)
        .map_err(|_| Failed::Unsupported("a statement of this size"))?;
    to.extend(tag);
    to.extend(length.to_be_bytes());
    to.extend_from_slice(body);
    Ok(())
}

/// The body of a message, read from the front: nothing is taken that is not there.
struct Body<'a>(&'a [u8]);

impl<'a> Body<'a> {
    fn take(&mut self, length: usize) -> Result<&'a [u8], Failed> {
        let (taken, rest) = self.0.split_at_checked(length).ok_or(Failed::Protocol)?;
        self.0 = rest;
        Ok(taken)
    }

    fn u16(&mut self) -> Result<u16, Failed> {
        let bytes = self.take(2)?.try_into().map_err(|_| Failed::Protocol)?;
        Ok(u16::from_be_bytes(bytes))
    }

    fn i32(&mut self) -> Result<i32, Failed> {
        let bytes = self.take(4)?.try_into().map_err(|_| Failed::Protocol)?;
        Ok(i32::from_be_bytes(bytes))
    }

    fn text(&mut self) -> Result<String, Failed> {
        let end = self
            .0
            .iter()
            .position(|&b| b == 0)
            .ok_or(Failed::Protocol)?;
        let text = String::from_utf8_lossy(self.take(end)?).into_owned();
        self.take(1)?;
        Ok(text)
    }

    fn end(&self) -> Result<(), Failed> {
        if self.0.is_empty() {
            Ok(())
        } else {
            Err(Failed::Protocol)
        }
    }
}

/// The column names of a `RowDescription`.
fn names(body: &[u8]) -> Result<Vec<String>, Failed> {
    let mut body = Body(body);
    let mut names = Vec::new();
    for _ in 0..body.u16()? {
        names.push(body.text()?);
        body.take(18)?;
    }
    body.end()?;
    Ok(names)
}

/// The values of a `DataRow`.
fn values(body: &[u8]) -> Result<Vec<Option<&[u8]>>, Failed> {
    let mut body = Body(body);
    let mut values = Vec::new();
    for _ in 0..body.u16()? {
        values.push(match body.i32()? {
            -1 => None,
            length => Some(body.take(usize::try_from(length).map_err(|_| Failed::Protocol)?)?),
        });
    }
    body.end()?;
    Ok(values)
}

/// The code and the message of an `ErrorResponse`.
fn error_fields(body: &[u8]) -> Result<(String, String), Failed> {
    let mut body = Body(body);
    let (mut code, mut message) = (String::new(), String::new());
    loop {
        match body.take(1)?[0] {
            0 => break,
            b'C' => code = body.text()?,
            b'M' => message = body.text()?,
            _ => {
                body.text()?;
            }
        }
    }
    body.end()?;
    let cut = |text: String, most| text.chars().take(most).collect();
    Ok((cut(code, MOST_CODE), cut(message, MOST_MESSAGE)))
}

/// An error of a statement. 57014 (`query_canceled`) is how the time limit ends one.
fn statement_error(body: &[u8]) -> Result<Failed, Failed> {
    let (code, message) = error_fields(body)?;
    Ok(match code.as_str() {
        "57014" => Failed::Timeout,
        _ => Failed::Database { code, message },
    })
}

fn login_error(body: &[u8]) -> Failed {
    match error_fields(body) {
        Ok((code, _)) if code == "28P01" || code == "28000" => Failed::Refused,
        Ok((code, message)) => Failed::Database { code, message },
        Err(failed) => failed,
    }
}
