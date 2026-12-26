//! `yard connect`: reach a server of this agent by its name.

use crate::commands::{Ctx, Failure};
use std::path::Path;
use switchyard_proto::Server;

#[derive(Debug, Clone, clap::Args)]
pub struct ConnectArgs {
    /// The server's name
    pub name: String,
    /// Seconds until the command is ended (0: never)
    #[arg(long, value_name = "SECONDS")]
    pub timeout: Option<u64>,
    /// Log in, run nothing, report
    #[arg(long)]
    pub check: bool,
    /// Session id (default: $SWITCHYARD_SESSION_ID)
    #[arg(long)]
    pub session: Option<String>,
    /// The command to run there
    #[arg(last = true)]
    pub command: Vec<String>,
}

/// How `ssh` is to be started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SshCommand {
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
}

pub fn ssh_command(
    _server: &Server,
    _yard: &Path,
    _command: &[String],
    _terminal: bool,
) -> Result<SshCommand, Failure> {
    Err(Failure::new("servers are not built yet"))
}

/// The exit code: the command's, or 255.
pub fn run(_ctx: &Ctx, _args: ConnectArgs) -> i32 {
    eprintln!("yard connect: servers are not built yet");
    255
}

/// `(outcome, detail)` of `servers.result`, from how `ssh` ended.
pub fn outcome(_exit: i32, _stderr_tail: &str) -> (&'static str, Option<String>) {
    (switchyard_proto::OUTCOME_FAILED, None)
}
