//! Postgres over any [`Stream`]: the login, and one statement inside a read-only transaction.

use super::transport::Stream;
pub use super::Refusal;
use super::{AskSecret, Ended, Failed, Limits, Login, RowSink};

/// A logged-in connection.
pub struct Session {
    _stream: Box<dyn Stream>,
}

impl Session {
    /// What a `CancelRequest` for this connection needs, if the server gave it.
    pub fn cancel_key(&self) -> Option<CancelKey> {
        None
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
    _stream: Box<dyn Stream>,
    _login: &Login,
    _ask: AskSecret,
    _verified_tls: bool,
    _limits: &Limits,
) -> Result<Session, Failed> {
    Err(Failed::Unsupported("Postgres is not built yet"))
}

/// Whether the first word of a statement, after white space, comments and `(`, is `SELECT`,
/// `WITH`, `VALUES`, `TABLE`, `SHOW` or `EXPLAIN`. [`read_only`] calls it before a byte is sent.
pub fn reads(_statement: &str) -> Result<(), Refusal> {
    Err(Refusal::Invalid("Postgres is not built yet".into()))
}

/// Runs the agent's statement, at most `rows` rows of it, and ends the connection's use.
pub fn read_only(
    _session: &mut Session,
    _statement: &str,
    _rows: u32,
    _sink: &mut dyn RowSink,
) -> Result<Ended, Failed> {
    Err(Failed::Unsupported("Postgres is not built yet"))
}

/// A statement of ours inside the same read-only transaction, before the agent's text.
/// `&'static str`, so that no text of an agent can reach it.
pub fn fixed(
    _session: &mut Session,
    _statement: &'static str,
) -> Result<Vec<Vec<Option<String>>>, Failed> {
    Err(Failed::Unsupported("Postgres is not built yet"))
}

/// Asks the server, on a second connection, to stop the running statement.
pub fn cancel(_target: &CancelKey, _connect: &dyn Fn() -> Result<Box<dyn Stream>, Failed>) {}
