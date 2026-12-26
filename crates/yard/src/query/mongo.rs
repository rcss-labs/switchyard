//! MongoDB over any [`Stream`]: the reading commands only, the login, and one command.

use super::transport::Stream;
use super::{AskSecret, Ended, Failed, Limits, Login, RowSink};
use std::fmt;

/// A command that only reads, as it is sent. [`command`] alone makes one.
#[derive(Debug, Clone)]
pub struct Command {
    document: bson::Document,
}

impl Command {
    pub fn document(&self) -> &bson::Document {
        &self.document
    }
}

/// Why the agent's text is not sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// Not a reading command.
    NotAllowed(String),
    /// A key that writes, such as `$out`.
    Writes(String),
    /// A key that runs JavaScript.
    Script(String),
    /// A key of the command itself that is not the agent's to set.
    Key(String),
    /// No JSON object, too large or too deep: the sentence.
    Invalid(String),
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("yard query only reads")
    }
}

/// The agent's JSON into the document that is sent. `$db` is the agent's never: `command` sets
/// `admin` for `listDatabases`, and [`run`] the server's database for the others.
pub fn command(_text: &str, _rows: u32, _seconds: u32) -> Result<Command, Refusal> {
    Err(Refusal::Invalid("MongoDB is not built yet".into()))
}

/// A logged-in connection.
pub struct Session {
    _stream: Box<dyn Stream>,
}

/// `hello`, then SCRAM where the deployment wants a login.
pub fn start(
    _stream: Box<dyn Stream>,
    _login: &Login,
    _ask: AskSecret,
    _limits: &Limits,
) -> Result<Session, Failed> {
    Err(Failed::Unsupported("MongoDB is not built yet"))
}

pub fn run(
    _session: &mut Session,
    _command: Command,
    _sink: &mut dyn RowSink,
) -> Result<Ended, Failed> {
    Err(Failed::Unsupported("MongoDB is not built yet"))
}

/// `connectionStatus` with `showPrivileges`, for the check of the login.
pub fn privileges(_session: &mut Session) -> Result<bson::Document, Failed> {
    Err(Failed::Unsupported("MongoDB is not built yet"))
}
