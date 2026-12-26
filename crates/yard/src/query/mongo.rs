//! MongoDB over any [`Stream`]: the reading commands only, the login, and one command.
//!
//! The protocol is `OP_MSG` alone (MongoDB 3.6 or newer), one request and one answer, without
//! compression. Nothing here follows a cursor.

use super::transport::Stream;
pub use super::Refusal;
use super::{AskSecret, Ended, Failed, Go, Limits, Login, RowSink, Secret};
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use bson::raw::{RawBsonRef, RawDocument};
use bson::spec::BinarySubtype;
use bson::{doc, Binary, Bson, Document, Utf8Lossy};
use hmac::digest::KeyInit;
use hmac::{Hmac, Mac};
use sha1::Sha1;
use sha2::{Digest, Sha256};
use std::fmt::Write as _;
use std::io::ErrorKind;
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

const READING: [&str; 9] = [
    "find",
    "aggregate",
    "count",
    "distinct",
    "listCollections",
    "listIndexes",
    "listDatabases",
    "collStats",
    "dbStats",
];
const EXPLAIN: &str = "explain";
const WRITING: [&str; 2] = ["$out", "$merge"];
const SCRIPTING: [&str; 3] = ["$where", "$function", "$accumulator"];
/// Options of a command that write, keep a cursor or belong to a session or a cluster. Keys of
/// the command that begin with `$` are refused too.
const NOT_THE_AGENTS: [&str; 13] = [
    "lsid",
    "txnNumber",
    "startTransaction",
    "startOrContinueTransaction",
    "autocommit",
    "stmtId",
    "stmtIds",
    "writeConcern",
    "bypassDocumentValidation",
    "tailable",
    "awaitData",
    "noCursorTimeout",
    "exchange",
];

const MAX_TEXT: usize = 1 << 20;
const MAX_DEPTH: usize = 100;
/// A server's answer: MongoDB's own largest message, and its nesting.
const MAX_MESSAGE: usize = 48_000_000;
const MAX_ANSWER_DEPTH: usize = 250;
/// The header, the flags, the kind of the section and the smallest document.
const MIN_MESSAGE: usize = 26;
/// Before the login the server is anybody.
const MAX_LOGIN_MESSAGE: usize = 1 << 20;
/// Values in an answer, at any depth: a small one in the message is a large one in memory.
const MAX_VALUES: usize = 2_000_000;
/// The server's own words about an error, in characters.
const MOST_CODE: usize = 64;
const MOST_MESSAGE: usize = 2000;
const LOGIN_TIME: Duration = Duration::from_secs(30);
/// What a command may take beyond its `maxTimeMS`.
const GRACE: Duration = Duration::from_secs(5);
/// For `killCursors`, when the answer is already here.
const LAST_WAIT: Duration = Duration::from_secs(1);
/// The codes of a command that needs a login.
const NEEDS_LOGIN: [i64; 2] = [13, 18];
const OP_MSG: i32 = 2013;
const CHECKSUM_PRESENT: u32 = 1;
/// `OP_MSG`.
const MIN_WIRE: i64 = 6;
/// Drivers refuse fewer; more would let a server keep `yard` busy.
const ITERATIONS: std::ops::RangeInclusive<u32> = 4096..=1_000_000;
const TIME_EXPIRED: i64 = 50;

/// A command that only reads, as it is sent. [`command`] alone makes one.
#[derive(Debug, Clone)]
pub struct Command {
    document: Document,
    rows: u32,
}

impl Command {
    pub fn document(&self) -> &Document {
        &self.document
    }
}

/// The agent's JSON into the document that is sent. `$db` is the agent's never: `command` sets
/// `admin` for `listDatabases`, and [`run`] the server's database for the others.
///
/// What is checked is the parsed document, and that document is what is sent: a key written
/// twice or extended JSON cannot make the two differ.
pub fn command(text: &str, rows: u32, seconds: u32) -> Result<Command, Refusal> {
    let invalid = |sentence: &str| Refusal::Invalid(sentence.into());
    if text.len() > MAX_TEXT {
        return Err(invalid("The command is longer than 1 MB."));
    }
    if too_deep(text) {
        return Err(invalid("The command is nested more than 100 levels deep."));
    }
    // Straight into a `Document`: a `serde_json::Value` would sort the keys and lose the command.
    let mut document: Document = serde_json::from_str(text).map_err(|error| {
        Refusal::Invalid(format!(
            "The command is not one JSON object (line {}, column {}).",
            error.line(),
            error.column()
        ))
    })?;

    if document.contains_key("$db") {
        return Err(Refusal::Key("$db".into()));
    }
    let mut name = first_key(&document)?;
    let explained = name == EXPLAIN;
    if explained {
        let inner = document
            .get_document(EXPLAIN)
            .map_err(|_| invalid("explain takes a command."))?;
        name = first_key(inner)?;
    }
    if !READING.contains(&name.as_str()) {
        return Err(Refusal::NotAllowed(name));
    }
    check_document(&document)?;
    check_options(&document)?;
    if let Ok(inner) = document.get_document_mut(EXPLAIN) {
        check_options(inner)?;
        inner.remove("singleBatch");
        inner.remove("maxTimeMS");
        if name == "aggregate" && !inner.contains_key("cursor") {
            inner.insert("cursor", Document::new());
        }
    }

    // With it a server hides that its 16 MB cut the answer. `limit` ends the cursor too.
    document.remove("singleBatch");
    if name == "listDatabases" {
        document.insert("$db", "admin");
    }
    // 0 would be no limit.
    document.insert("maxTimeMS", i64::from(seconds.max(1)) * 1000);
    if !explained {
        limit(&mut document, &name, i64::from(rows) + 1)?;
    }
    // A zero byte in a key cannot be written as BSON.
    if document.to_vec().is_err() {
        return Err(invalid("The command has a key with a zero byte."));
    }
    Ok(Command { document, rows })
}

fn first_key(document: &Document) -> Result<String, Refusal> {
    document
        .keys()
        .next()
        .cloned()
        .ok_or_else(|| Refusal::Invalid("The command is empty.".into()))
}

/// Counted on the text, so that no parser has to go down a text that is too deep.
fn too_deep(text: &str) -> bool {
    let (mut depth, mut quoted, mut escaped) = (0usize, false, false);
    for byte in text.bytes() {
        if quoted {
            quoted = escaped || byte != b'"';
            escaped = !escaped && byte == b'\\';
            continue;
        }
        match byte {
            b'"' => quoted = true,
            b'{' | b'[' => {
                depth += 1;
                if depth > MAX_DEPTH {
                    return true;
                }
            }
            b'}' | b']' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    false
}

/// Writing stages, JavaScript and waiting stages, at any depth.
fn check_document(document: &Document) -> Result<(), Refusal> {
    for (key, value) in document {
        let key = key.as_str();
        if WRITING.contains(&key) {
            return Err(Refusal::Writes(key.into()));
        }
        // What the server itself uses, some of which runs JavaScript from plain strings.
        if SCRIPTING.contains(&key) || key.starts_with("$_internal") {
            return Err(Refusal::Script(key.into()));
        }
        if key == "$changeStream" {
            return Err(Refusal::Invalid(
                "$changeStream waits for changes. yard query only reads what is there.".into(),
            ));
        }
        check_value(value)?;
    }
    Ok(())
}

fn check_value(value: &Bson) -> Result<(), Refusal> {
    match value {
        Bson::Document(document) => check_document(document),
        Bson::Array(values) => values.iter().try_for_each(check_value),
        Bson::JavaScriptCode(_) | Bson::JavaScriptCodeWithScope(_) => {
            Err(Refusal::Script("$code".into()))
        }
        _ => Ok(()),
    }
}

fn check_options(command: &Document) -> Result<(), Refusal> {
    match command
        .keys()
        .find(|key| NOT_THE_AGENTS.contains(&key.as_str()) || key.starts_with('$'))
    {
        Some(key) => Err(Refusal::Key(key.clone())),
        None => Ok(()),
    }
}

/// One row more than is shown, to know whether there are more.
fn limit(command: &mut Document, name: &str, most: i64) -> Result<(), Refusal> {
    match name {
        "find" => {
            let asked = match command.get("limit") {
                Some(Bson::Int32(n)) => i64::from(*n),
                Some(Bson::Int64(n)) => *n,
                Some(Bson::Double(n)) => *n as i64,
                _ => 0,
            };
            let ours = if asked > 0 { asked.min(most) } else { most };
            command.insert("limit", ours);
            command.insert("batchSize", ours);
        }
        "aggregate" => {
            let Ok(pipeline) = command.get_array_mut("pipeline") else {
                return Err(Refusal::Invalid("aggregate takes a pipeline array.".into()));
            };
            pipeline.push(Bson::Document(doc! {"$limit": most}));
            command.insert("cursor", doc! {"batchSize": most});
        }
        "listCollections" | "listIndexes" => {
            command.insert("cursor", doc! {"batchSize": most});
        }
        _ => {}
    }
    Ok(())
}

/// A logged-in connection.
pub struct Session {
    stream: Box<dyn Stream>,
    database: String,
    request: i32,
    /// The largest message that is taken now.
    most: usize,
    /// The stream times out when the server says nothing; this one ends a server that says a
    /// little now and then.
    deadline: Instant,
    patience: Duration,
}

impl Session {
    /// How long a command may take here, instead of its limit and a few seconds more.
    pub fn set_patience(&mut self, patience: Duration) {
        self.patience = patience;
    }
}

/// `hello`, then SCRAM where the deployment wants a login.
pub fn start(
    stream: Box<dyn Stream>,
    login: &Login,
    ask: AskSecret,
    limits: &Limits,
) -> Result<Session, Failed> {
    let mut session = Session {
        stream,
        database: login.database.clone(),
        request: 0,
        most: MAX_LOGIN_MESSAGE,
        deadline: Instant::now() + LOGIN_TIME,
        patience: Duration::from_secs(u64::from(limits.seconds.max(1))) + GRACE,
    };
    let hello = session.call(&doc! {
        "hello": 1,
        "saslSupportedMechs": format!("admin.{}", login.user),
        "$db": "admin",
    })?;
    answered(&hello)?;
    if number(&hello, "maxWireVersion").unwrap_or(0) < MIN_WIRE {
        return Err(Failed::Unsupported("MongoDB older than 3.6"));
    }
    // `hello` does not say whether a login is needed: a command that needs one does.
    let probe = session.call(&readable(doc! {
        "listCollections": 1,
        "filter": {"name": ""},
        "nameOnly": true,
        "$db": &login.database,
    }))?;
    if let Err(refused) = answered(&probe) {
        if !number(&probe, "code").is_some_and(|code| NEEDS_LOGIN.contains(&code)) {
            return Err(refused);
        }
        let mechanism = Mechanism::offered(&hello)?;
        let password = ask()?;
        // Getting the password may have taken the owner a while.
        session.deadline = Instant::now() + LOGIN_TIME;
        session.log_in(mechanism, &login.user, &password)?;
    }
    session.most = MAX_MESSAGE;
    Ok(session)
}

pub fn run(
    session: &mut Session,
    command: Command,
    sink: &mut dyn RowSink,
) -> Result<Ended, Failed> {
    let mut document = command.document;
    if !document.contains_key("$db") {
        document.insert("$db", &session.database);
    }
    session.deadline = Instant::now() + session.patience;
    let mut reply = session.call(&readable(document))?;
    answered(&reply)?;

    let rows = command.rows as usize;
    let Ok(cursor) = reply.get_document("cursor") else {
        // The other commands answer with one document: one row, without the server's envelope.
        for key in ["ok", "$clusterTime", "operationTime"] {
            reply.remove(key);
        }
        sink.document(&reply);
        return Ok(Ended { more: false });
    };
    let batch = cursor
        .get_array("firstBatch")
        .map_err(|_| Failed::Protocol)?;
    let open = number(cursor, "id").ok_or(Failed::Protocol)?;
    let mut more = open != 0 || batch.len() > rows;
    for (index, row) in batch.iter().take(rows).enumerate() {
        let row = row.as_document().ok_or(Failed::Protocol)?;
        if sink.document(row) == Go::Stop {
            more = more || index + 1 < batch.len();
            break;
        }
    }
    if open != 0 {
        session.kill(cursor.get_str("ns").unwrap_or_default(), open);
    }
    Ok(Ended { more })
}

/// `connectionStatus` with `showPrivileges`, for the check of the login.
pub fn privileges(session: &mut Session) -> Result<Document, Failed> {
    session.deadline = Instant::now() + session.patience;
    let reply = session.call(&readable(doc! {
        "connectionStatus": 1,
        "showPrivileges": true,
        "$db": "admin",
    }))?;
    answered(&reply)?;
    Ok(reply)
}

/// Also on a secondary, which refuses a read that does not say so.
fn readable(mut command: Document) -> Document {
    command.insert("$readPreference", doc! {"mode": "primaryPreferred"});
    command
}

fn number(document: &Document, key: &str) -> Option<i64> {
    match document.get(key)? {
        Bson::Int32(n) => Some(i64::from(*n)),
        Bson::Int64(n) => Some(*n),
        Bson::Double(n) => Some(*n as i64),
        _ => None,
    }
}

/// A command's own error.
fn answered(reply: &Document) -> Result<(), Failed> {
    if number(reply, "ok") == Some(1) {
        return Ok(());
    }
    let code = number(reply, "code").unwrap_or_default();
    if code == TIME_EXPIRED {
        return Err(Failed::Timeout);
    }
    let cut = |text: &str, most: usize| text.chars().take(most).collect::<String>();
    Err(Failed::Database {
        code: reply
            .get_str("codeName")
            .map_or_else(|_| code.to_string(), |name| cut(name, MOST_CODE)),
        message: cut(reply.get_str("errmsg").unwrap_or_default(), MOST_MESSAGE),
    })
}

fn lost(error: std::io::Error) -> Failed {
    match error.kind() {
        ErrorKind::TimedOut | ErrorKind::WouldBlock => Failed::Timeout,
        _ => Failed::Closed,
    }
}

impl Session {
    /// One `OP_MSG` and its answer.
    fn call(&mut self, command: &Document) -> Result<Document, Failed> {
        let body = command.to_vec().map_err(|_| Failed::Protocol)?;
        self.request = self.request.wrapping_add(1);
        let length = i32::try_from(body.len() + 21).map_err(|_| Failed::Protocol)?;
        let mut message = Vec::with_capacity(body.len() + 21);
        for word in [length, self.request, 0, OP_MSG, 0] {
            message.extend_from_slice(&word.to_le_bytes());
        }
        // The kind of the one section: a body.
        message.push(0);
        message.extend_from_slice(&body);
        self.stream.write_all(&message).map_err(lost)?;
        self.stream.flush().map_err(lost)?;
        self.receive()
    }

    fn fill(&mut self, mut buffer: &mut [u8]) -> Result<(), Failed> {
        while !buffer.is_empty() {
            if Instant::now() > self.deadline {
                return Err(Failed::Timeout);
            }
            match self.stream.read(buffer) {
                Ok(0) => return Err(Failed::Closed),
                Ok(read) => buffer = &mut buffer[read..],
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Err(error) => return Err(lost(error)),
            }
        }
        Ok(())
    }

    fn receive(&mut self) -> Result<Document, Failed> {
        let mut length = [0; 4];
        self.fill(&mut length)?;
        let length = usize::try_from(i32::from_le_bytes(length)).map_err(|_| Failed::Protocol)?;
        if !(MIN_MESSAGE..=self.most).contains(&length) {
            return Err(Failed::Protocol);
        }
        // Grows with what arrives: the length is only the server's word.
        let mut message = Vec::new();
        while message.len() < length - 4 {
            let have = message.len();
            message.resize(have + (length - 4 - have).min(64 * 1024), 0);
            self.fill(&mut message[have..])?;
        }
        let word = |at: usize| i32::from_le_bytes(message[at..at + 4].try_into().expect("4 bytes"));
        let flags = word(12) as u32;
        // The low 16 bits must be understood; `moreToCome` was not asked for.
        if word(4) != self.request
            || word(8) != OP_MSG
            || flags & 0xffff & !CHECKSUM_PRESENT != 0
            || message[16] != 0
        {
            return Err(Failed::Protocol);
        }
        let end = message.len() - if flags & CHECKSUM_PRESENT != 0 { 4 } else { 0 };
        let body = message.get(17..end).ok_or(Failed::Protocol)?;
        let raw = RawDocument::from_bytes(body).map_err(|_| Failed::Protocol)?;
        bounded(raw, MAX_ANSWER_DEPTH, &mut 0)?;
        // A text that is not UTF-8 in somebody's data must not hide the rest.
        Utf8Lossy::<Document>::try_from(raw)
            .map(|document| document.0)
            .map_err(|_| Failed::Protocol)
    }

    /// Ends a cursor that stayed open. The answer is read and not looked at.
    fn kill(&mut self, namespace: &str, id: i64) {
        if let Some((database, collection)) = namespace.split_once('.') {
            self.deadline = Instant::now() + LAST_WAIT;
            let _ = self.call(&doc! {"killCursors": collection, "cursors": [id], "$db": database});
        }
    }

    fn sasl(
        &mut self,
        mut request: Document,
        payload: &[u8],
    ) -> Result<(Document, String), Failed> {
        request.insert(
            "payload",
            Binary {
                subtype: BinarySubtype::Generic,
                bytes: payload.to_vec(),
            },
        );
        request.insert("$db", "admin");
        let reply = self.call(&request)?;
        if number(&reply, "ok") != Some(1) {
            return Err(Failed::Refused);
        }
        let payload = reply
            .get_binary_generic("payload")
            .ok()
            .and_then(|bytes| String::from_utf8(bytes.clone()).ok())
            .ok_or(Failed::Protocol)?;
        Ok((reply, payload))
    }

    /// SCRAM (RFC 5802) without channel binding, for a user of `admin`.
    fn log_in(
        &mut self,
        mechanism: Mechanism,
        user: &str,
        password: &Secret,
    ) -> Result<(), Failed> {
        let mut random = [0u8; 24];
        // SAFETY: the buffer is ours and its length is given; at most 256 bytes are allowed.
        if unsafe { libc::getentropy(random.as_mut_ptr().cast(), random.len()) } != 0 {
            return Err(Failed::Unsupported("no random numbers"));
        }
        let nonce = STANDARD.encode(random);
        let name = user.replace('=', "=3D").replace(',', "=2C");
        let first = format!("n={name},r={nonce}");
        let (reply, challenge) = self.sasl(
            doc! {
                "saslStart": 1,
                "mechanism": mechanism.name(),
                "options": {"skipEmptyExchange": true},
            },
            format!("n,,{first}").as_bytes(),
        )?;
        let conversation = reply
            .get("conversationId")
            .cloned()
            .ok_or(Failed::Protocol)?;

        let part = |letter: &str| {
            challenge
                .split(',')
                .find_map(|part| part.strip_prefix(letter))
                .ok_or(Failed::Protocol)
        };
        let both = part("r=")?;
        let salt = STANDARD.decode(part("s=")?).map_err(|_| Failed::Protocol)?;
        let iterations: u32 = part("i=")?.parse().map_err(|_| Failed::Protocol)?;
        let ours = both.len() > nonce.len() && both.starts_with(&nonce);
        if !ours || !ITERATIONS.contains(&iterations) {
            return Err(Failed::Protocol);
        }
        // `biws` is the header `n,,` in base64.
        let answer = format!("c=biws,r={both}");
        let signed = format!("{first},{challenge},{answer}");
        let (proof, server) = mechanism.sums(user, password, &salt, iterations, &signed)?;

        let (mut reply, last) = self.sasl(
            doc! {"saslContinue": 1, "conversationId": conversation.clone()},
            format!("{answer},p={}", STANDARD.encode(proof)).as_bytes(),
        )?;
        // The server proves that it knows the password too, before anything else is sent.
        let signature = last
            .split(',')
            .find_map(|part| part.strip_prefix("v="))
            .and_then(|text| STANDARD.decode(text).ok())
            .ok_or(Failed::Protocol)?;
        if !server.is(&signature) {
            return Err(Failed::Protocol);
        }
        if !reply.get_bool("done").unwrap_or(false) {
            // A server that does not know `skipEmptyExchange`.
            reply = self
                .sasl(
                    doc! {"saslContinue": 1, "conversationId": conversation},
                    b"",
                )?
                .0;
        }
        match reply.get_bool("done") {
            Ok(true) => Ok(()),
            _ => Err(Failed::Protocol),
        }
    }
}

/// That an answer is nested little enough and holds few enough values to be read.
fn bounded(document: &RawDocument, levels: usize, values: &mut usize) -> Result<(), Failed> {
    if levels == 0 {
        return Err(Failed::Protocol);
    }
    for element in document.iter() {
        let (_, value) = element.map_err(|_| Failed::Protocol)?;
        *values += 1;
        if *values > MAX_VALUES {
            return Err(Failed::Unsupported(
                "an answer with more than 2,000,000 values",
            ));
        }
        let inner = match value {
            RawBsonRef::Document(inner) => inner,
            // An array is written as a document.
            RawBsonRef::Array(inner) => {
                RawDocument::from_bytes(inner.as_bytes()).map_err(|_| Failed::Protocol)?
            }
            RawBsonRef::JavaScriptCodeWithScope(code) => code.scope,
            _ => continue,
        };
        bounded(inner, levels - 1, values)?;
    }
    Ok(())
}

#[derive(Debug, Clone, Copy)]
enum Mechanism {
    Sha256,
    Sha1,
}

/// What the server has to answer to the proof.
enum ServerProof {
    Sha256(Hmac<Sha256>),
    Sha1(Hmac<Sha1>),
}

impl ServerProof {
    fn is(self, signature: &[u8]) -> bool {
        match self {
            ServerProof::Sha256(mac) => mac.verify_slice(signature).is_ok(),
            ServerProof::Sha1(mac) => mac.verify_slice(signature).is_ok(),
        }
    }
}

impl Mechanism {
    /// SCRAM-SHA-256, else SCRAM-SHA-1. A server that names none (an old one, or one that has
    /// no such user) is asked for SCRAM-SHA-1, as the drivers do.
    fn offered(hello: &Document) -> Result<Self, Failed> {
        let Ok(offered) = hello.get_array("saslSupportedMechs") else {
            return Ok(Mechanism::Sha1);
        };
        let has = |name: &str| offered.iter().any(|one| one.as_str() == Some(name));
        if has("SCRAM-SHA-256") {
            Ok(Mechanism::Sha256)
        } else if has("SCRAM-SHA-1") || offered.is_empty() {
            Ok(Mechanism::Sha1)
        } else {
            Err(Failed::Unsupported("a login other than SCRAM"))
        }
    }

    fn name(self) -> &'static str {
        match self {
            Mechanism::Sha256 => "SCRAM-SHA-256",
            Mechanism::Sha1 => "SCRAM-SHA-1",
        }
    }

    /// The client's proof and the server's. The password, its MD5 form, the salted password
    /// and the keys are kept in buffers that are wiped. Not wiped: what SASLprep allocates for
    /// itself, the hash states, and the arrays that the crates hand over by value.
    fn sums(
        self,
        user: &str,
        password: &Secret,
        salt: &[u8],
        iterations: u32,
        signed: &str,
    ) -> Result<(Vec<u8>, ServerProof), Failed> {
        match self {
            Mechanism::Sha256 => {
                let prepared = Zeroizing::new(match stringprep::saslprep(password.expose()) {
                    Ok(prepared) => prepared.into_owned(),
                    Err(_) => password.expose().to_owned(),
                });
                let mut salted = Zeroizing::new([0u8; 32]);
                pbkdf2::pbkdf2_hmac::<Sha256>(
                    prepared.as_bytes(),
                    salt,
                    iterations,
                    salted.as_mut(),
                );
                let (proof, server) = proofs::<Hmac<Sha256>, Sha256>(salted.as_ref(), signed)?;
                Ok((proof, ServerProof::Sha256(server)))
            }
            Mechanism::Sha1 => {
                // MongoDB's form of the password for this mechanism: an MD5 of it, in hex.
                let mut md5 = md5::Md5::new();
                for part in [user, ":mongo:", password.expose()] {
                    md5::Digest::update(&mut md5, part.as_bytes());
                }
                let digest = Zeroizing::new(<[u8; 16]>::from(md5::Digest::finalize(md5)));
                let mut hex = Zeroizing::new(String::with_capacity(32));
                for byte in digest.iter() {
                    let _ = write!(*hex, "{byte:02x}");
                }
                let mut salted = Zeroizing::new([0u8; 20]);
                pbkdf2::pbkdf2_hmac::<Sha1>(hex.as_bytes(), salt, iterations, salted.as_mut());
                let (proof, server) = proofs::<Hmac<Sha1>, Sha1>(salted.as_ref(), signed)?;
                Ok((proof, ServerProof::Sha1(server)))
            }
        }
    }
}

fn keyed<M: Mac + KeyInit>(key: &[u8], data: &[u8]) -> Result<M, Failed> {
    let mut mac = <M as KeyInit>::new_from_slice(key).map_err(|_| Failed::Protocol)?;
    mac.update(data);
    Ok(mac)
}

/// The proof of the client, and the sum that the server's signature must be.
fn proofs<M: Mac + KeyInit, H: Digest>(
    salted: &[u8],
    signed: &str,
) -> Result<(Vec<u8>, M), Failed> {
    let sum = |key: &[u8], data: &[u8]| -> Result<Zeroizing<Vec<u8>>, Failed> {
        let mac: M = keyed(key, data)?;
        Ok(Zeroizing::new(mac.finalize().into_bytes().to_vec()))
    };
    let client = sum(salted, b"Client Key")?;
    let stored = Zeroizing::new(H::digest(client.as_slice()).to_vec());
    let signature = sum(&stored, signed.as_bytes())?;
    let proof = client
        .iter()
        .zip(signature.iter())
        .map(|(a, b)| a ^ b)
        .collect();
    let server = keyed(&sum(salted, b"Server Key")?, signed.as_bytes())?;
    Ok((proof, server))
}
