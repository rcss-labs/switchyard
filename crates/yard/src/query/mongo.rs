//! MongoDB over any [`Stream`]: the reading commands only, the login, and one command.

use super::transport::Stream;
pub use super::Refusal;
use super::{AskSecret, Ended, Failed, Limits, Login, RowSink};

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
