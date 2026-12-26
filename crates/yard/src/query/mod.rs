//! `yard query`: read a database of this agent by its name (`docs/api.md`, "Databases").
//!
//! Here are the command and the types that the parts share. `yard` speaks both protocols itself:
//! [`postgres`] and [`mongo`] run over a [`transport::Stream`], which [`tls`] and [`through`]
//! make.

pub mod access;
pub mod aws;
pub mod mongo;
pub mod output;
pub mod postgres;
pub mod through;
pub mod tls;
pub mod transport;

use crate::client::{self, CallError};
use crate::commands::{Ctx, Failure};
use crate::servers::{self, plain};
use crate::{paths, rdp};
use aws::AwsFailed;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use chrono::{DateTime, Utc};
use output::Table;
use postgres::CancelKey;
use serde_json::{json, Value};
use std::fmt;
use std::io::{ErrorKind, Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};
use switchyard_proto::databases::{default_port, is_database};
use switchyard_proto::{
    method, Access, AccessReport, AwsLogin, Server, Servers, AUTH_AWS_SSO, DETAIL_BUILD,
    DETAIL_CPU, DETAIL_NAME, DETAIL_REFUSED, DETAIL_TIMEOUT, KEY_TYPE_X509, KEY_TYPE_X509_CA,
    OUTCOME_AWS_LOGIN, OUTCOME_FAILED, OUTCOME_HOST_KEY, OUTCOME_NO_PROGRAM, OUTCOME_NO_TLS,
    OUTCOME_OK, OUTCOME_REFUSED, OUTCOME_UNREACHABLE, PROBLEM_HOST_KEY_CHANGED,
    PROBLEM_HOST_KEY_NEW, PROTOCOL_POSTGRES, PROTOCOL_SSH, STATE_NEEDS_YOU, TLS_CA, TLS_NONE,
    TLS_PINNED, TLS_PUBLIC, TRUST_AUTHORITY, TRUST_NONE,
};
use tls::{NoTls, Shown, Start, TlsFailed, Trust};
use transport::{NotReached, Patience, Stream};

pub use switchyard_proto::databases::Limits;
/// A password or token: `Debug` is redacted and the memory is wiped on drop.
pub use switchyard_secrets::Secret;

#[derive(Debug, Clone, clap::Args)]
pub struct QueryArgs {
    /// The database's name
    pub name: String,
    /// One statement (MongoDB: one command as JSON); read from stdin when left out
    #[arg(allow_hyphen_values = true)]
    pub statement: Option<String>,
    /// At most this many rows, up to the owner's limit
    #[arg(long, value_name = "N")]
    pub rows: Option<u32>,
    /// At most this many seconds, up to the owner's limit
    #[arg(long, value_name = "SECONDS")]
    pub timeout: Option<u32>,
    /// One JSON object for each row
    #[arg(long)]
    pub json: bool,
    /// Session id (default: $SWITCHYARD_SESSION_ID)
    #[arg(long)]
    pub session: Option<String>,
}

/// Who logs in, and into which database.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Login {
    pub user: String,
    /// Postgres: the user's name where the owner left it out.
    pub database: String,
}

/// Gives the password. A client calls it at most once, and only when the database asks.
pub type AskSecret<'a> = &'a mut dyn FnMut() -> Result<Secret, Failed>;

/// Why the agent's text is not sent: [`postgres::reads`] and [`mongo::command`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// SQL whose first word is not a reading one; the word is empty when there is none.
    Word(String),
    /// Not a reading command of MongoDB.
    NotAllowed(String),
    /// A key that writes, such as `$out`.
    Writes(String),
    /// A key that runs JavaScript.
    Script(String),
    /// A key of the command itself that is not the agent's to set.
    Key(String),
    /// Text that cannot be read, too large or too deep: the sentence.
    Invalid(String),
}

/// The names are the agent's own text: control characters are dropped.
impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let plain = |text: &str| text.chars().filter(|c| !c.is_control()).collect::<String>();
        match self {
            Refusal::Word(word) => write!(
                f,
                "yard query only reads: {} is not one of SELECT, WITH, VALUES, TABLE, SHOW, \
                 EXPLAIN.",
                plain(word)
            ),
            Refusal::NotAllowed(name) => write!(
                f,
                "yard query only reads: {} is not one of find, aggregate, count, distinct, \
                 listCollections, listIndexes, listDatabases, collStats, dbStats, explain.",
                plain(name)
            ),
            Refusal::Writes(key) => write!(f, "{} writes. yard query only reads.", plain(key)),
            Refusal::Script(key) => {
                write!(f, "{} runs JavaScript. yard query only reads.", plain(key))
            }
            Refusal::Key(key) => write!(f, "{} is not yours to set.", plain(key)),
            Refusal::Invalid(sentence) => f.write_str(&plain(sentence)),
        }
    }
}

/// Why a database could not be used, or a statement not run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failed {
    /// The database refused the login.
    Refused,
    /// The statement was refused before anything was sent.
    NotReading(Refusal),
    /// The statement's own error: the only place a database's text is kept.
    Database {
        code: String,
        message: String,
    },
    /// The password itself was asked for without verified TLS. Nothing was sent.
    WantsClearPassword,
    /// The secret was not given: the caller of `AskSecret` knows why.
    NoSecret,
    /// What the database wants and `yard` does not do.
    Unsupported(&'static str),
    /// The statement began a `COPY`.
    Copy,
    Timeout,
    Closed,
    /// The database sent what is no part of the protocol.
    Protocol,
}

/// Where the rows of an answer go. Postgres calls `columns` once and then `row`; MongoDB calls
/// `document` for each.
pub trait RowSink {
    fn columns(&mut self, names: &[String]);
    /// The values as text; `None` is no value.
    fn row(&mut self, values: &[Option<&[u8]>]) -> Go;
    fn document(&mut self, document: &bson::Document) -> Go;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Go {
    More,
    /// Enough: the rest is not read.
    Stop,
}

/// How an answer ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ended {
    /// There are more rows than were asked for.
    pub more: bool,
}

/// The exit code when nothing ran.
const NOT_RUN: i32 = 255;
const WATCH_EVERY: Duration = Duration::from_secs(15);
const TICK: Duration = Duration::from_millis(20);
const CALL_TIMEOUT: Duration = Duration::from_secs(10);
/// The key store may have to ask the owner.
const SECRET_TIMEOUT: Duration = Duration::from_secs(30);
/// Of the report of a call that is over already.
const LAST_CALL: Duration = Duration::from_secs(2);
const CONNECT_LIMIT: Duration = Duration::from_secs(10);
/// What the database gets on top of the statement's limit.
const GRACE: Duration = Duration::from_secs(5);
/// Of one token of AWS.
const AWS_LIMIT: Duration = Duration::from_secs(20);
/// What a read waits for on top of the statement's limit.
const ANSWER_GRACE: Duration = Duration::from_secs(3);
const CANCEL_WAIT: Duration = Duration::from_secs(2);
/// Of the try, which Core ends after 52 seconds.
const CHECK_SECONDS: u32 = 30;
const MAX_RESPONSE: usize = 8 << 20;
const MOST_STATEMENT: u64 = 1 << 20;
/// Of the database's own words.
const MOST_MESSAGE: usize = 2000;
/// Of `servers.result.detail`.
const MOST_DETAIL: usize = 200;

/// What the agent's text became.
pub enum Statement {
    Sql(String),
    Mongo(mongo::Command),
}

/// The `ssh` that carries a stream: it ends when this is dropped.
pub trait Hold: Send {
    /// After the stream broke: what `ssh` says of it, if the failure is its server's.
    fn failure(&mut self) -> Option<Failure>;
}

impl Hold for through::Tunnel {
    fn failure(&mut self) -> Option<Failure> {
        through::Tunnel::failure(self)
    }
}

pub type Show<'a> = &'a mut dyn FnMut(&[u8]) -> Result<Shown, Failure>;
/// A connection and the handle of its timeouts.
pub type Dialed = (Box<dyn Stream>, Patience);
pub type Held = (Box<dyn Stream>, Patience, Box<dyn Hold>);

/// How a database is reached. What is not replaced is what `yard` does; the tests replace it.
pub trait Way: Send + Sync {
    fn usable(&self) -> Result<(), NoTls> {
        tls::usable()
    }
    fn token(
        &self,
        login: &AwsLogin,
        address: &str,
        port: u16,
        user: &str,
        limit: Duration,
    ) -> Result<Secret, AwsFailed> {
        aws::token_within(login, address, port, user, limit)
    }
    /// Ends an `aws` that still runs when the call is over.
    fn stop_token(&self) {}
    fn direct(&self, address: &str, port: u16, limit: Duration) -> Result<Dialed, NotReached> {
        transport::direct(address, port, limit)
    }
    fn through(
        &self,
        ctx: &Ctx,
        session: &str,
        list: &Servers,
        database: &str,
        jump: &Server,
        target: (&str, u16),
    ) -> Result<Held, Failure> {
        let (stream, tunnel) = through::open(ctx, session, list, database, jump, target)?;
        let patience = tunnel.patience();
        Ok((stream, patience, Box::new(tunnel)))
    }
    fn tls(
        &self,
        stream: Box<dyn Stream>,
        name: &str,
        trust: Trust,
        start: Start,
        show: Show,
    ) -> Result<Box<dyn Stream>, TlsFailed> {
        tls::connect(stream, name, trust, start, show)
    }
    /// How often the list is asked for a removed or revised database.
    fn watch_every(&self) -> Duration {
        WATCH_EVERY
    }
    /// From now on a signal is only noted, for [`Way::signalled`].
    fn watch_signals(&self) {}
    /// From now on a signal ends `yard` at once again: nothing is left that it has to end.
    fn restore_signals(&self) {}
    /// Whether `yard` was told to end.
    fn signalled(&self) -> bool {
        false
    }
}

/// The two protocols.
pub trait Database: Send + Sync {
    #[allow(clippy::too_many_arguments)]
    fn login(
        &self,
        protocol: &str,
        stream: Box<dyn Stream>,
        login: &Login,
        ask: AskSecret,
        verified_tls: bool,
        limits: &Limits,
    ) -> Result<Box<dyn Session>, Failed>;

    /// Whether the login is to be checked again.
    fn due(&self, access: Option<&Access>, now: DateTime<Utc>) -> bool {
        access::due(access, now)
    }
}

/// A logged-in connection.
pub trait Session {
    fn cancel_key(&self) -> Option<CancelKey> {
        None
    }
    fn check(&mut self) -> Result<AccessReport, Failed>;
    /// Opens what the statement runs in, so that its refusal is not taken for the statement's.
    fn begin(&mut self) -> Result<(), Failed> {
        Ok(())
    }
    fn run(
        &mut self,
        statement: Statement,
        rows: u32,
        sink: &mut dyn RowSink,
    ) -> Result<Ended, Failed>;
}

/// The exit code: 0; 1 when the database refused the statement; 255 when nothing ran.
pub fn run(ctx: &Ctx, args: QueryArgs) -> i32 {
    run_with(
        ctx,
        args,
        Arc::new(Real),
        Arc::new(Real),
        &mut std::io::stdin().lock(),
        &mut std::io::stdout().lock(),
        &mut std::io::stderr(),
    )
}

/// The try of a database, for `yard connect NAME --check`: log in and check the login.
pub fn check(ctx: &Ctx, session: &str, list: &Servers, server: &Server) -> i32 {
    check_with(
        ctx,
        session,
        list,
        server,
        Arc::new(Real),
        Arc::new(Real),
        &mut std::io::stdout().lock(),
        &mut std::io::stderr(),
    )
}

/// [`run`] with the way, the protocols and the three standard streams of the caller.
#[doc(hidden)]
pub fn run_with(
    ctx: &Ctx,
    args: QueryArgs,
    way: Arc<dyn Way>,
    database: Arc<dyn Database>,
    input: &mut dyn Read,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let name = args.name.clone();
    match prepare(ctx, args, input) {
        Ok(job) => job.run(way, database, out, err),
        Err(Stop::Named(sentence)) => say(err, "query", &format!("{name}: {sentence}")),
        Err(Stop::Said(sentence)) => say(err, "query", &sentence),
    }
}

#[doc(hidden)]
#[allow(clippy::too_many_arguments)]
pub fn check_with(
    ctx: &Ctx,
    session: &str,
    list: &Servers,
    server: &Server,
    way: Arc<dyn Way>,
    database: Arc<dyn Database>,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let job = usable(list, server, true).and_then(|()| {
        let limits = server.limits.unwrap_or_default();
        let limits = Limits {
            seconds: limits.seconds.min(CHECK_SECONDS),
            ..limits
        };
        Job::new(ctx, session, list, server, limits).map(|mut job| {
            job.check = true;
            job
        })
    });
    match job {
        Ok(job) => job.run(way, database, out, err),
        Err(Stop::Named(sentence)) => say(err, "connect", &format!("{}: {sentence}", server.name)),
        Err(Stop::Said(sentence)) => say(err, "connect", &sentence),
    }
}

/// Why nothing ran, before there was a connection.
enum Stop {
    /// Of the database: its name goes in front.
    Named(String),
    /// A sentence of its own.
    Said(String),
}

fn named(sentence: impl Into<String>) -> Stop {
    Stop::Named(sentence.into())
}

/// Says why on stderr, without control characters, and gives the exit code.
fn say(err: &mut dyn Write, command: &str, sentence: &str) -> i32 {
    let _ = writeln!(err, "yard {command}: {}", plain(sentence));
    NOT_RUN
}

/// The steps that need nothing of the database: the list, the statement and the limits.
fn prepare(ctx: &Ctx, args: QueryArgs, input: &mut dyn Read) -> Result<Job, Stop> {
    let said = |sentence: String| Stop::Said(sentence);
    let session = paths::session_id(args.session.clone())
        .ok_or_else(|| said("no session id: pass --session or set SWITCHYARD_SESSION_ID".into()))?;
    let (_, list) =
        servers::fetch(ctx, &session, CALL_TIMEOUT).map_err(|failure| said(failure.message))?;
    let Some(server) = list
        .servers
        .iter()
        .find(|s| s.name.eq_ignore_ascii_case(&args.name))
    else {
        let names: Vec<&str> = list.servers.iter().map(|s| s.name.as_str()).collect();
        return Err(said(if names.is_empty() {
            "This agent has no servers. Only the user can add one.".into()
        } else {
            format!(
                "there is no server named {}. The servers of this agent: {}.",
                args.name,
                names.join(", ")
            )
        }));
    };
    let name = &server.name;
    if !is_database(&server.protocol) {
        return Err(said(format!(
            "{name} is a server. Use `yard connect {name}`."
        )));
    }
    usable(&list, server, false)?;
    if args.rows == Some(0) || args.timeout == Some(0) {
        return Err(named("--rows and --timeout are at least 1."));
    }
    let owner = server.limits.unwrap_or_default();
    let limits = Limits {
        seconds: args.timeout.map_or(owner.seconds, |s| s.min(owner.seconds)),
        rows: args.rows.map_or(owner.rows, |r| r.min(owner.rows)),
    };
    let text = match args.statement {
        Some(text) => text,
        None => {
            let mut bytes = Vec::new();
            input
                .take(MOST_STATEMENT + 1)
                .read_to_end(&mut bytes)
                .map_err(|e| named(format!("The statement could not be read: {e}")))?;
            // A character may be cut at the limit: the length is looked at first.
            if bytes.len() as u64 > MOST_STATEMENT {
                return Err(named("The statement is longer than 1 MB."));
            }
            String::from_utf8(bytes).map_err(|_| named("The statement is not UTF-8."))?
        }
    };
    if text.len() as u64 > MOST_STATEMENT {
        return Err(named("The statement is longer than 1 MB."));
    }
    let statement = if server.protocol == PROTOCOL_POSTGRES {
        postgres::reads(&text).map_err(|refusal| named(refusal.to_string()))?;
        Statement::Sql(text)
    } else {
        mongo::command(&text, limits.rows, limits.seconds)
            .map(Statement::Mongo)
            .map_err(|refusal| named(refusal.to_string()))?
    };
    let mut job = Job::new(ctx, &session, &list, server, limits)?;
    job.statement = Some(statement);
    job.json = args.json;
    Ok(job)
}

/// Whether this database may be tried now.
fn usable(list: &Servers, server: &Server, check: bool) -> Result<(), Stop> {
    if !list.usable {
        let note = list.note.as_deref();
        return Err(named(note.unwrap_or("Servers cannot be used now.")));
    }
    // Core holds no password back where there is none, as with an AWS login.
    if let Some(access) = server.access.as_ref().filter(|a| !a.reads_only) {
        return Err(named(can_write(&access.findings)));
    }
    if server.state != STATE_NEEDS_YOU {
        return Ok(());
    }
    let problem = server.problem.as_ref();
    let kind = problem.map(|p| p.kind.as_str());
    let why = match kind {
        Some(PROBLEM_HOST_KEY_NEW | PROBLEM_HOST_KEY_CHANGED) if check => return Ok(()),
        Some(PROBLEM_HOST_KEY_NEW) => "Its certificate has to be accepted in Switchyard.",
        Some(PROBLEM_HOST_KEY_CHANGED) => "Its certificate has changed.",
        _ => problem.map_or("It needs the user.", |p| p.text.as_str()),
    };
    Err(named(format!("{why} Wait for the user.")))
}

fn can_write(findings: &[String]) -> String {
    let findings: Vec<&str> = findings.iter().map(|f| f.trim_end_matches('.')).collect();
    format!(
        "This login can write: {}. Use a login that can only read.",
        findings.join("; ")
    )
}

/// One connection to a database: what the thread that makes it and the one that watches it need.
struct Job {
    socket: PathBuf,
    session: String,
    server: Server,
    /// The SSH server it is reached through.
    jump: Option<Server>,
    list: Servers,
    port: u16,
    limits: Limits,
    attempt: String,
    statement: Option<Statement>,
    check: bool,
    json: bool,
}

/// What the two threads share.
#[derive(Default)]
struct Shared {
    /// The call is over: nothing is sent or reported any more.
    ended: bool,
    /// Core is being told, or has been told, how this attempt ended.
    reported: bool,
    /// The telling is over.
    told: bool,
    /// The statement is on its way.
    sent: bool,
    /// The `ssh`: ends when taken from here.
    tunnel: Option<Box<dyn Hold>>,
    cancel: Option<Cancel>,
}

/// What a `CancelRequest` needs.
#[derive(Clone)]
struct Cancel {
    key: CancelKey,
    /// The certificate that Core accepted on the statement's connection.
    certificate: Option<Vec<u8>>,
    trust: Option<Trust>,
}

fn lock(shared: &Mutex<Shared>) -> MutexGuard<'_, Shared> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

/// How the thread of the database ended.
enum End {
    /// The statement's rows, and whether there are more.
    Rows(Box<Table>, bool),
    Checked,
    Time,
    Statement {
        code: String,
        message: String,
    },
    Stopped(Stop),
}

impl Job {
    fn new(
        ctx: &Ctx,
        session: &str,
        list: &Servers,
        server: &Server,
        limits: Limits,
    ) -> Result<Job, Stop> {
        let jump = match &server.through {
            Some(id) => Some(
                list.servers
                    .iter()
                    .find(|s| s.id == *id && s.protocol == PROTOCOL_SSH)
                    .cloned()
                    .ok_or_else(|| named("The server that it is reached through is gone."))?,
            ),
            None => None,
        };
        let port = server
            .port
            .or_else(|| default_port(&server.protocol))
            .ok_or_else(|| named("This `yard` cannot connect to it."))?;
        Ok(Job {
            socket: ctx.socket.clone(),
            session: session.into(),
            server: server.clone(),
            jump,
            list: list.clone(),
            port,
            limits,
            attempt: rdp::Attempt::random_name().map_err(named)?,
            statement: None,
            check: false,
            json: false,
        })
    }

    fn mode(&self) -> &str {
        self.server.tls.as_ref().map_or("", |tls| tls.mode.as_str())
    }

    fn call(&self, method: &str, mut params: Value, limit: Duration) -> Result<Value, CallError> {
        params["session_id"] = json!(self.session);
        params["id"] = json!(self.server.id);
        params["revision"] = json!(self.server.revision);
        params["attempt"] = json!(self.attempt);
        client::call(&self.socket, method, params, limit, MAX_RESPONSE)
    }

    /// `servers.result`, once: an `ok` or how the attempt failed. Nothing after the end.
    fn report(
        &self,
        shared: &Mutex<Shared>,
        outcome: &str,
        detail: &str,
        access: Option<&AccessReport>,
    ) {
        {
            let mut shared = lock(shared);
            if shared.ended || shared.reported {
                return;
            }
            shared.reported = true;
        }
        self.tell(outcome, detail, access, CALL_TIMEOUT);
        lock(shared).told = true;
    }

    fn tell(&self, outcome: &str, detail: &str, access: Option<&AccessReport>, limit: Duration) {
        let mut params = json!({"outcome": outcome});
        if !detail.is_empty() {
            params["detail"] = json!(detail);
        }
        if let Some(access) = access {
            params["access"] = json!(access);
        }
        // A Core that cannot be told changes nothing for the caller.
        let _ = self.call(method::SERVERS_RESULT, params, limit);
    }

    /// Reports and gives the sentence that the agent reads.
    fn failed(
        &self,
        shared: &Mutex<Shared>,
        outcome: &str,
        detail: &str,
        sentence: impl Into<String>,
    ) -> Stop {
        self.report(shared, outcome, detail, None);
        named(sentence)
    }

    /// The same for `failed`, where the sentence is the detail.
    fn gave_up(&self, shared: &Mutex<Shared>, sentence: String) -> Stop {
        let detail: String = plain(&sentence).chars().take(MOST_DETAIL).collect();
        self.failed(shared, OUTCOME_FAILED, &detail, sentence)
    }

    /// What the `ssh` on the way says, when the stream broke because of it.
    fn tunnel_failure(&self, shared: &Mutex<Shared>) -> Option<String> {
        // Not under the lock: it waits for `ssh` to end and tells Core.
        let mut tunnel = lock(shared).tunnel.take()?;
        let failure = tunnel.failure();
        let mut held = lock(shared);
        if !held.ended {
            held.tunnel = Some(tunnel);
        } else {
            drop(held);
        }
        Some(failure?.message)
    }

    /// The failure of the server on the way, or of its forward: a whole sentence.
    fn through_failed(&self, shared: &Mutex<Shared>, message: String) -> Stop {
        let detail: String = plain(&message).chars().take(MOST_DETAIL).collect();
        self.report(shared, OUTCOME_FAILED, &detail, None);
        self.on_the_way(message)
    }

    /// A sentence of the way: the database's name goes in front where it is not already.
    fn on_the_way(&self, message: String) -> Stop {
        if message.starts_with(&format!("{} goes through ", plain(&self.server.name))) {
            Stop::Said(message)
        } else {
            named(message)
        }
    }

    fn not_reached(&self, shared: &Mutex<Shared>, why: NotReached) -> Stop {
        let address = &self.server.address;
        let (detail, why) = match why {
            NotReached::Refused => (
                DETAIL_REFUSED,
                format!("nothing answers on port {}", self.port),
            ),
            NotReached::Timeout => (
                DETAIL_TIMEOUT,
                format!("no answer in {} seconds", CONNECT_LIMIT.as_secs()),
            ),
            NotReached::Name => (DETAIL_NAME, "the name was not found".into()),
            NotReached::NoRoute => {
                return self.failed(
                    shared,
                    OUTCOME_UNREACHABLE,
                    "",
                    format!("There is no way to {address} from here."),
                )
            }
        };
        self.failed(
            shared,
            OUTCOME_UNREACHABLE,
            detail,
            format!("Could not reach {address}: {why}."),
        )
    }

    fn no_tls(&self, shared: &Mutex<Shared>, why: NoTls) -> Stop {
        let detail = match why {
            NoTls::Cpu => DETAIL_CPU,
            NoTls::Build => DETAIL_BUILD,
        };
        let sentence = why.sentence(&self.list.computer);
        self.failed(shared, OUTCOME_NO_TLS, detail, sentence)
    }

    fn tls_failed(&self, shared: &Mutex<Shared>, failed: TlsFailed) -> Stop {
        let address = &self.server.address;
        let authority = match self.mode() {
            TLS_CA => "the chosen authority",
            _ => "a known authority",
        };
        let sentence = match failed {
            TlsFailed::NotAccepted(shown) => {
                let sentence = match shown {
                    Shown::Changed => format!("The certificate of {address} has changed."),
                    _ => format!("The certificate of {address} has to be accepted in Switchyard."),
                };
                return self.failed(shared, OUTCOME_HOST_KEY, "", sentence);
            }
            // Core could not be asked, or refused: there is nothing to tell it.
            TlsFailed::NotShown(failure) => return named(failure.message),
            TlsFailed::NoTls(why) => return self.no_tls(shared, why),
            TlsFailed::NotOffered => format!("{address} offers no TLS. Nothing was sent."),
            TlsFailed::UnknownAuthority => {
                format!("The certificate of {address} is not signed by {authority}.")
            }
            TlsFailed::WrongName => format!("The certificate of {address} is for another name."),
            TlsFailed::Expired => {
                format!("The certificate of {address} has expired or is not valid yet.")
            }
            TlsFailed::CaUsedAsEndEntity => format!(
                "The certificate of {address} is itself an authority: use \"This certificate \
                 only\"."
            ),
            TlsFailed::Timeout => {
                return self.failed(
                    shared,
                    OUTCOME_UNREACHABLE,
                    DETAIL_TIMEOUT,
                    format!("{address} did not answer in time."),
                )
            }
            TlsFailed::Closed => format!("{address} closed the connection during TLS."),
            TlsFailed::Handshake => format!("TLS with {address} failed."),
        };
        self.gave_up(shared, sentence)
    }

    /// `servers.host_key` with the server's certificate, and what Core says of it.
    fn show(&self, certificate: &[u8]) -> Result<Shown, Failure> {
        let key = STANDARD.encode(certificate);
        let mut params =
            json!({"asked": self.server.address, "key_type": KEY_TYPE_X509, "key": key});
        if self.mode() != TLS_PINNED {
            params["trust"] = json!(TRUST_AUTHORITY);
        }
        let lines = self.host_key(params)?;
        // "ASKED x509 KEY"
        let shown = [KEY_TYPE_X509, key.as_str()];
        let accepted = lines
            .iter()
            .any(|line| line.split_whitespace().skip(1).eq(shown));
        Ok(match (accepted, lines.is_empty()) {
            (true, _) => Shown::Accepted,
            (false, true) => Shown::New,
            (false, false) => Shown::Changed,
        })
    }

    fn host_key(&self, params: Value) -> Result<Vec<String>, Failure> {
        let answer = self
            .call(method::SERVERS_HOST_KEY, params, CALL_TIMEOUT)
            .map_err(core_says)?;
        let lines = answer["lines"].as_array().into_iter().flatten();
        Ok(lines
            .filter_map(|l| l.as_str().map(str::to_string))
            .collect())
    }

    /// The certificates of the owner's CA file.
    fn authority(&self) -> Result<Vec<Vec<u8>>, Failure> {
        let lines = self.host_key(json!({"asked": self.server.address}))?;
        let certificates: Vec<Vec<u8>> = lines
            .iter()
            .filter_map(|line| {
                let mut words = line.split_whitespace().skip(1);
                (words.next() == Some(KEY_TYPE_X509_CA))
                    .then(|| STANDARD.decode(words.next()?).ok())
                    .flatten()
            })
            .collect();
        if certificates.is_empty() {
            return Err(Failure::new("Core gave no certificate of the authority."));
        }
        Ok(certificates)
    }

    /// The password, from Core's answer. What the client read of the line cannot be reached.
    fn secret(&self) -> Result<Secret, String> {
        let mut answer = self
            .call(
                method::SERVERS_SECRET,
                json!({"prompt": self.server.protocol}),
                SECRET_TIMEOUT,
            )
            .map_err(|e| core_says(e).message)?;
        match answer["secret"].take() {
            Value::String(secret) => Ok(Secret::new(secret)),
            // without the answer itself in the text
            _ => Err("Core gave no password.".into()),
        }
    }

    fn aws_token(
        &self,
        shared: &Mutex<Shared>,
        way: &dyn Way,
        deadline: Instant,
    ) -> Result<Option<Secret>, Stop> {
        if self.server.auth != AUTH_AWS_SSO {
            return Ok(None);
        }
        let Some(aws) = &self.server.aws else {
            return Err(named("The AWS login has no profile."));
        };
        let user = self.server.user.as_deref().unwrap_or_default();
        let (profile, computer) = (&aws.profile, &self.list.computer);
        let limit = deadline
            .saturating_duration_since(Instant::now())
            .min(AWS_LIMIT);
        way.token(aws, &self.server.address, self.port, user, limit)
            .map(Some)
            .map_err(|failed| match failed {
                AwsFailed::NoProgram => self.failed(
                    shared,
                    OUTCOME_NO_PROGRAM,
                    "",
                    format!("There is no `aws` program on {computer}."),
                ),
                AwsFailed::NotSso => self.failed(
                    shared,
                    OUTCOME_AWS_LOGIN,
                    "profile",
                    format!("{profile} is not an SSO profile."),
                ),
                AwsFailed::Expired => self.failed(
                    shared,
                    OUTCOME_AWS_LOGIN,
                    "",
                    format!(
                        "The AWS login of {profile} has expired. Run `aws sso login --profile \
                         {profile}` on {computer}."
                    ),
                ),
                AwsFailed::Failed => self.failed(
                    shared,
                    OUTCOME_FAILED,
                    "yard: aws made no token",
                    "aws made no token for the login.",
                ),
            })
    }

    /// Connects, logs in, checks the login when that is due and runs the statement. Nothing of
    /// the agent's text is sent unless everything before it worked.
    fn work(
        &self,
        statement: Option<Statement>,
        shared: &Mutex<Shared>,
        way: &dyn Way,
        database: &dyn Database,
        deadline: Instant,
    ) -> End {
        // Before anything connects, so that a login of AWS that is over is said at once.
        let connected = self
            .aws_token(shared, way, deadline)
            .and_then(|mut token| self.connect(shared, way, database, &mut token, statement));
        match connected {
            Ok(end) => end,
            Err(stop) => End::Stopped(stop),
        }
    }

    fn connect(
        &self,
        shared: &Mutex<Shared>,
        way: &dyn Way,
        database: &dyn Database,
        token: &mut Option<Secret>,
        statement: Option<Statement>,
    ) -> Result<End, Stop> {
        let core = |failure: Failure| named(failure.message);
        let address = self.server.address.as_str();
        let trust = match self.mode() {
            TLS_PUBLIC => Some(Trust::Public),
            TLS_CA => Some(Trust::Authority(self.authority().map_err(core)?)),
            TLS_PINNED => Some(Trust::Pinned),
            TLS_NONE if self.jump.is_some() => None,
            _ => {
                return Err(named(
                    "This `yard` cannot check the certificate as it is set.",
                ))
            }
        };
        let (stream, patience) = match &self.jump {
            Some(jump) => {
                let ctx = Ctx {
                    socket: self.socket.clone(),
                    session: Some(self.session.clone()),
                };
                let (stream, patience, tunnel) = way
                    .through(
                        &ctx,
                        &self.session,
                        &self.list,
                        &self.server.name,
                        jump,
                        (address, self.port),
                    )
                    .map_err(|failure| self.through_failed(shared, failure.message))?;
                let mut held = lock(shared);
                // Dropped here when the call is over: `ssh` does not stay.
                if !held.ended {
                    held.tunnel = Some(tunnel);
                }
                (stream, patience)
            }
            None => way
                .direct(address, self.port, CONNECT_LIMIT)
                .map_err(|why| self.not_reached(shared, why))?,
        };
        let mut certificate = None;
        let stream = match &trust {
            None => {
                self.host_key(json!({"asked": address, "trust": TRUST_NONE}))
                    .map_err(core)?;
                stream
            }
            Some(trust) => {
                let start = match self.server.protocol.as_str() {
                    PROTOCOL_POSTGRES => Start::Postgres,
                    _ => Start::Direct,
                };
                let mut show = |leaf: &[u8]| {
                    let shown = self.show(leaf)?;
                    if shown == Shown::Accepted {
                        certificate = Some(leaf.to_vec());
                    }
                    Ok(shown)
                };
                way.tls(stream, address, trust.clone(), start, &mut show)
                    .map_err(|failed| match self.tunnel_failure(shared) {
                        Some(message) => self.through_failed(shared, message),
                        None => self.tls_failed(shared, failed),
                    })?
            }
        };

        let user = self.server.user.clone().unwrap_or_default();
        let login = Login {
            database: self.server.database.clone().unwrap_or_else(|| user.clone()),
            user,
        };
        let mut no_secret = None;
        let mut ask = || match token.take() {
            Some(token) => Ok(token),
            None => self.secret().map_err(|sentence| {
                no_secret = Some(sentence);
                Failed::NoSecret
            }),
        };
        let logged_in = database.login(
            &self.server.protocol,
            stream,
            &login,
            &mut ask,
            trust.is_some(),
            &self.limits,
        );
        let mut session = logged_in.map_err(|failed| match no_secret.take() {
            // Core keeps its own reason.
            Some(sentence) => named(sentence),
            None => self.login_failed(shared, failed),
        })?;
        // Longer than the statement's own limit, so that the database's word on it is heard.
        patience.set(Duration::from_secs(u64::from(self.limits.seconds)) + ANSWER_GRACE);
        lock(shared).cancel = session.cancel_key().map(|key| Cancel {
            key,
            certificate,
            trust,
        });

        if self.check || database.due(self.server.access.as_ref(), Utc::now()) {
            let report = session
                .check()
                .map_err(|failed| self.check_failed(shared, failed))?;
            self.report(shared, OUTCOME_OK, "", Some(&report));
            if !report.reads_only {
                return Err(named(can_write(&report.findings)));
            }
        } else {
            self.report(shared, OUTCOME_OK, "", None);
        }
        if self.check {
            return Ok(End::Checked);
        }
        let Some(statement) = statement else {
            return Err(named("There is no statement."));
        };
        // Refused here, it is the session that was refused and not the agent's statement.
        session
            .begin()
            .map_err(|failed| self.login_failed(shared, failed))?;
        {
            let mut held = lock(shared);
            if held.ended {
                return Ok(End::Time);
            }
            held.sent = true;
        }
        let mut table = Table::new(self.json, &self.server.hide);
        if let Statement::Mongo(command) = &statement {
            let command = command.document();
            if command.keys().next().is_some_and(|name| name == "distinct") {
                if let Ok(key) = command.get_str("key") {
                    table.distinct(key);
                }
            }
        }
        match session.run(statement, self.limits.rows, &mut table) {
            Ok(ended) => Ok(End::Rows(Box::new(table), ended.more)),
            Err(Failed::Database { code, message }) => Ok(End::Statement { code, message }),
            Err(Failed::Timeout) => Ok(End::Time),
            Err(failed) => Err(match self.tunnel_failure(shared) {
                Some(message) => self.through_failed(shared, message),
                None => named(match failed {
                    Failed::NotReading(refusal) => refusal.to_string(),
                    Failed::Copy => "COPY is not run.".into(),
                    Failed::Closed => "The database closed the connection.".into(),
                    Failed::Protocol => "The database sent what cannot be read.".into(),
                    Failed::Unsupported(what) => format!("yard does not do {what}."),
                    _ => "The statement was not run.".into(),
                }),
            }),
        }
    }

    fn login_failed(&self, shared: &Mutex<Shared>, failed: Failed) -> Stop {
        if matches!(failed, Failed::Closed | Failed::Timeout | Failed::Protocol) {
            if let Some(message) = self.tunnel_failure(shared) {
                return self.through_failed(shared, message);
            }
        }
        let address = &self.server.address;
        match failed {
            Failed::Refused => self.failed(
                shared,
                OUTCOME_REFUSED,
                "",
                "The database refused the login.",
            ),
            // The database's words are for stderr only.
            Failed::Database { code, message } => self.failed(
                shared,
                OUTCOME_FAILED,
                "yard: the database did not take the login",
                format!("The database did not take the login: {code}: {message}"),
            ),
            Failed::WantsClearPassword => self.gave_up(
                shared,
                format!("{address} asks for the password in the clear. Use a certificate."),
            ),
            Failed::Unsupported(what) => self.gave_up(
                shared,
                format!("yard cannot log in: it does not do {what}."),
            ),
            Failed::Timeout => {
                self.gave_up(shared, "The database did not answer the login.".into())
            }
            Failed::Closed => self.gave_up(shared, "The database closed the connection.".into()),
            _ => self.gave_up(shared, "The database sent what cannot be read.".into()),
        }
    }

    fn check_failed(&self, shared: &Mutex<Shared>, failed: Failed) -> Stop {
        let why = match failed {
            Failed::Database { code, message } => format!(": {code}: {message}"),
            Failed::Timeout => ": no answer in time.".into(),
            _ => ".".into(),
        };
        self.failed(
            shared,
            OUTCOME_FAILED,
            "yard: the login could not be checked",
            format!("The login could not be checked{why}"),
        )
    }

    /// The call: the database on a thread of its own, and here the time, the signals and the
    /// list.
    fn run(
        mut self,
        way: Arc<dyn Way>,
        database: Arc<dyn Database>,
        out: &mut dyn Write,
        err: &mut dyn Write,
    ) -> i32 {
        let command = if self.check { "connect" } else { "query" };
        let name = self.server.name.clone();
        let seconds = self.limits.seconds;
        let shared = Arc::new(Mutex::new(Shared::default()));
        if self.mode() != TLS_NONE {
            if let Err(why) = way.usable() {
                return finish_stopped(err, command, &name, self.no_tls(&shared, why));
            }
        }
        // From here on nothing that blocks keeps the call from ending: not the way, not TLS,
        // not `aws`.
        way.watch_signals();
        let deadline = Instant::now() + Duration::from_secs(u64::from(seconds)) + GRACE;
        let watcher = self.watcher(way.watch_every());
        let statement = self.statement.take();
        let job = Arc::new(self);
        let (done, worked) = mpsc::channel();
        // The thread stays until the call is over: `ssh` ends with the thread that started it.
        let (release, released) = mpsc::channel::<()>();
        {
            let (job, shared, way) = (job.clone(), shared.clone(), way.clone());
            std::thread::spawn(move || {
                let (way, database) = (way.as_ref(), database.as_ref());
                let _ = done.send(job.work(statement, &shared, way, database, deadline));
                let _ = released.recv();
            });
        }
        // `None`: the call is ended from here.
        let (end, why) = loop {
            match worked.recv_timeout(TICK) {
                Ok(End::Time) => break (None, Ending::Time),
                Ok(end) => break (Some(end), Ending::Done),
                Err(RecvTimeoutError::Disconnected) => break (None, Ending::Broke),
                Err(RecvTimeoutError::Timeout) => {}
            }
            if way.signalled() {
                break (None, Ending::Signal);
            }
            if watcher.gone.load(Ordering::SeqCst) {
                break (None, Ending::Removed);
            }
            if Instant::now() >= deadline {
                break (None, Ending::Time);
            }
        };
        drop(watcher);
        // A report of the other thread that is under way would be lost with the process.
        let until = Instant::now() + LAST_CALL;
        while Instant::now() < until {
            let held = lock(&shared);
            if !held.reported || held.told {
                break;
            }
            drop(held);
            std::thread::sleep(TICK);
        }
        let (sent, reported, tunnel, cancel) = {
            let mut held = lock(&shared);
            held.ended = true;
            (
                held.sent,
                held.reported,
                held.tunnel.take(),
                held.cancel.take(),
            )
        };
        // Through a server there is no second way to it: the database's own limit ends it.
        if let (None, Some(cancel)) = (&end, cancel) {
            if job.jump.is_none() {
                send_cancel(way.clone(), job.server.address.clone(), job.port, cancel);
            }
        }
        let mut tunnel = tunnel;
        let on_the_way = match (&end, why, &mut tunnel) {
            (None, Ending::Time, Some(tunnel)) if !sent => tunnel.failure(),
            _ => None,
        };
        drop(tunnel);
        drop(release);
        if end.is_none() {
            way.stop_token();
        }
        // Printing may block for ever on a reader that stopped. A signal that was noted before
        // this is looked at once more.
        way.restore_signals();
        if end.is_some() && way.signalled() {
            return say(err, command, &format!("{name}: Told to end."));
        }

        match end {
            Some(End::Rows(table, more)) => {
                let (cut, rows) = (table.cut(), table.rows());
                if let Err(error) = table.finish(out).and_then(|()| out.flush()) {
                    // A reader that has enough and left is no failure.
                    if error.kind() != ErrorKind::BrokenPipe {
                        return unwritten(err, command, &name, &error);
                    }
                }
                if cut {
                    let _ = writeln!(err, "Cut at 1 MB.");
                } else if more {
                    let _ = writeln!(err, "{} shown; there are more.", counted(rows, "row"));
                }
                0
            }
            Some(End::Checked) => {
                match writeln!(out, "{}: Reads only.", plain(&name)).and_then(|()| out.flush()) {
                    Err(e) if e.kind() != ErrorKind::BrokenPipe => {
                        unwritten(err, command, &name, &e)
                    }
                    _ => 0,
                }
            }
            Some(End::Statement { code, message }) => {
                let text: String = plain(&format!("{code}: {message}"))
                    .chars()
                    .take(MOST_MESSAGE)
                    .collect();
                let _ = writeln!(err, "{text}");
                1
            }
            Some(End::Stopped(stop)) => finish_stopped(err, command, &name, stop),
            Some(End::Time) | None => {
                let (sentence, detail) = match why {
                    Ending::Time => (
                        format!("No answer in {}.", counted(seconds as usize, "second")),
                        "yard: stopped at the time limit",
                    ),
                    Ending::Signal => ("Told to end.".into(), "yard: told to end"),
                    Ending::Removed => (
                        "The database was removed or changed.".into(),
                        "yard: the database was removed or changed",
                    ),
                    Ending::Done | Ending::Broke => (
                        "yard stopped unexpectedly.".into(),
                        "yard: stopped unexpectedly",
                    ),
                };
                if !reported {
                    job.tell(OUTCOME_FAILED, detail, None, LAST_CALL);
                }
                if let Some(failure) = on_the_way {
                    finish_stopped(err, command, &name, job.on_the_way(failure.message))
                } else if sent && matches!(why, Ending::Time) {
                    let _ = writeln!(
                        err,
                        "Stopped after {}.",
                        counted(seconds as usize, "second")
                    );
                    1
                } else {
                    say(err, command, &format!("{name}: {sentence}"))
                }
            }
        }
    }

    /// Asks the list again and again; `gone` is raised when the database is removed or its
    /// address or login is another. It ends when the answer is dropped.
    fn watcher(&self, every: Duration) -> Watcher {
        let gone = Arc::new(AtomicBool::new(false));
        let (stop, stopped) = mpsc::channel::<()>();
        let ctx = Ctx {
            socket: self.socket.clone(),
            session: None,
        };
        let session = self.session.clone();
        // The database, and the server on the way: a change of either ends the call.
        let watched: Vec<(String, u64)> = std::iter::once(&self.server)
            .chain(&self.jump)
            .map(|s| (s.id.clone(), s.revision))
            .collect();
        let raised = gone.clone();
        std::thread::spawn(move || {
            while stopped.recv_timeout(every) == Err(RecvTimeoutError::Timeout) {
                // An answer that does not come changes nothing.
                let Ok((_, list)) = servers::fetch(&ctx, &session, CALL_TIMEOUT) else {
                    continue;
                };
                let there = |(id, revision): &(String, u64)| {
                    let same = |s: &Server| s.id == *id && s.revision == *revision;
                    list.servers.iter().any(same)
                };
                if !watched.iter().all(there) {
                    raised.store(true, Ordering::SeqCst);
                    return;
                }
            }
        });
        Watcher { gone, _stop: stop }
    }
}

struct Watcher {
    gone: Arc<AtomicBool>,
    _stop: mpsc::Sender<()>,
}

#[derive(Clone, Copy)]
enum Ending {
    Done,
    Broke,
    Time,
    Signal,
    Removed,
}

fn unwritten(err: &mut dyn Write, command: &str, name: &str, error: &std::io::Error) -> i32 {
    say(
        err,
        command,
        &format!("{name}: The answer could not be written: {error}"),
    )
}

fn finish_stopped(err: &mut dyn Write, command: &str, name: &str, stop: Stop) -> i32 {
    match stop {
        Stop::Named(sentence) => say(err, command, &format!("{name}: {sentence}")),
        Stop::Said(sentence) => say(err, command, &sentence),
    }
}

fn counted(count: usize, word: &str) -> String {
    let s = if count == 1 { "" } else { "s" };
    format!("{count} {word}{s}")
}

fn core_says(error: CallError) -> Failure {
    match error {
        CallError::Rpc(e) => Failure::new(e.message),
        other => other.into(),
    }
}

/// A `CancelRequest` on a connection of its own, verified like the first one, and waited for
/// only a moment.
fn send_cancel(way: Arc<dyn Way>, address: String, port: u16, cancel: Cancel) {
    let (done, sent) = mpsc::channel();
    std::thread::spawn(move || {
        let connect = || {
            let (stream, _) = way
                .direct(&address, port, CANCEL_WAIT)
                .map_err(|_| Failed::Closed)?;
            // The key of the query goes only to the server that showed the accepted certificate.
            let (Some(trust), Some(accepted)) = (cancel.trust.clone(), &cancel.certificate) else {
                return Err(Failed::Closed);
            };
            let mut same = |leaf: &[u8]| {
                Ok(if leaf == accepted.as_slice() {
                    Shown::Accepted
                } else {
                    Shown::Changed
                })
            };
            way.tls(stream, &address, trust, Start::Postgres, &mut same)
                .map_err(|_| Failed::Closed)
        };
        postgres::cancel(&cancel.key, &connect);
        let _ = done.send(());
    });
    let _ = sent.recv_timeout(CANCEL_WAIT);
}

/// What `yard` itself does; the tests replace it.
struct Real;

impl Way for Real {
    fn stop_token(&self) {
        aws::stop();
    }
    fn watch_signals(&self) {
        signals::watch();
    }
    fn restore_signals(&self) {
        signals::restore();
    }
    fn signalled(&self) -> bool {
        signals::received()
    }
}

impl Database for Real {
    fn login(
        &self,
        protocol: &str,
        stream: Box<dyn Stream>,
        login: &Login,
        ask: AskSecret,
        verified_tls: bool,
        limits: &Limits,
    ) -> Result<Box<dyn Session>, Failed> {
        Ok(if protocol == PROTOCOL_POSTGRES {
            Box::new(postgres::start(stream, login, ask, verified_tls, limits)?)
        } else {
            Box::new(mongo::start(stream, login, ask, limits)?)
        })
    }
}

impl Session for postgres::Session {
    fn cancel_key(&self) -> Option<CancelKey> {
        postgres::Session::cancel_key(self)
    }

    fn begin(&mut self) -> Result<(), Failed> {
        postgres::begin(self)
    }

    fn check(&mut self) -> Result<AccessReport, Failed> {
        postgres::fixed(self, access::POSTGRES_CHECK).map(|rows| access::of_postgres(&rows))
    }

    fn run(
        &mut self,
        statement: Statement,
        rows: u32,
        sink: &mut dyn RowSink,
    ) -> Result<Ended, Failed> {
        match statement {
            Statement::Sql(text) => postgres::read_only(self, &text, rows, sink),
            Statement::Mongo(_) => Err(Failed::Protocol),
        }
    }
}

impl Session for mongo::Session {
    fn check(&mut self) -> Result<AccessReport, Failed> {
        mongo::privileges(self).map(|status| access::of_mongo(&status))
    }

    fn run(
        &mut self,
        statement: Statement,
        _rows: u32,
        sink: &mut dyn RowSink,
    ) -> Result<Ended, Failed> {
        match statement {
            // The command was made with the limit of rows.
            Statement::Mongo(command) => mongo::run(self, command, sink),
            Statement::Sql(_) => Err(Failed::Protocol),
        }
    }
}

/// SIGINT, SIGTERM and SIGHUP end the call, and `ssh` with it.
mod signals {
    use std::sync::atomic::{AtomicBool, Ordering};

    static RECEIVED: AtomicBool = AtomicBool::new(false);

    extern "C" fn on_signal(_: libc::c_int) {
        RECEIVED.store(true, Ordering::SeqCst);
    }

    pub fn received() -> bool {
        RECEIVED.load(Ordering::SeqCst)
    }

    pub fn watch() {
        for signal in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
            // SAFETY: a zeroed sigaction with a handler that only stores to an atomic. A signal
            // that the caller ignores (nohup) stays ignored.
            unsafe {
                let mut old: libc::sigaction = std::mem::zeroed();
                libc::sigaction(signal, std::ptr::null(), &mut old);
                if old.sa_sigaction == libc::SIG_IGN {
                    continue;
                }
                let mut act: libc::sigaction = std::mem::zeroed();
                act.sa_sigaction = on_signal as *const () as usize;
                act.sa_flags = libc::SA_RESTART;
                libc::sigemptyset(&mut act.sa_mask);
                libc::sigaction(signal, &act, std::ptr::null_mut());
            }
        }
    }

    /// The default again for what [`watch`] took.
    pub fn restore() {
        for signal in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
            // SAFETY: a zeroed sigaction is the default one.
            unsafe {
                let mut old: libc::sigaction = std::mem::zeroed();
                libc::sigaction(signal, std::ptr::null(), &mut old);
                if old.sa_sigaction == on_signal as *const () as usize {
                    let mut act: libc::sigaction = std::mem::zeroed();
                    act.sa_sigaction = libc::SIG_DFL;
                    libc::sigemptyset(&mut act.sa_mask);
                    libc::sigaction(signal, &act, std::ptr::null_mut());
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refused_statement_is_a_sentence() {
        for (refusal, sentence) in [
            (
                Refusal::Word("D\u{1b}O".into()),
                "yard query only reads: DO is not one of SELECT, WITH, VALUES, TABLE, SHOW, EXPLAIN.",
            ),
            (
                Refusal::NotAllowed("insert".into()),
                "yard query only reads: insert is not one of find, aggregate, count, distinct, \
                 listCollections, listIndexes, listDatabases, collStats, dbStats, explain.",
            ),
            (Refusal::Writes("$out".into()), "$out writes. yard query only reads."),
            (
                Refusal::Script("$where".into()),
                "$where runs JavaScript. yard query only reads.",
            ),
            (Refusal::Key("lsid".into()), "lsid is not yours to set."),
            (Refusal::Invalid("Not JSON.".into()), "Not JSON."),
        ] {
            assert_eq!(refusal.to_string(), sentence);
        }
    }
}
