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

use crate::commands::Ctx;
use std::fmt;
use switchyard_proto::{Server, Servers};

pub use switchyard_proto::databases::Limits;
/// A password or token: `Debug` is redacted and the memory is wiped on drop.
pub use switchyard_secrets::Secret;

#[derive(Debug, Clone, clap::Args)]
pub struct QueryArgs {
    /// The database's name
    pub name: String,
    /// One statement (MongoDB: one command as JSON); read from stdin when left out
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

/// The exit code: 0; 1 when the database refused the statement; 255 when nothing ran.
pub fn run(_ctx: &Ctx, _args: QueryArgs) -> i32 {
    eprintln!("yard query: not built yet");
    NOT_RUN
}

/// The try of a database, for `yard connect NAME --check`: log in and check the login.
pub fn check(_ctx: &Ctx, _session: &str, _list: &Servers, _server: &Server) -> i32 {
    eprintln!("yard query: not built yet");
    NOT_RUN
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
