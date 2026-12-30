//! `yard routine`: an agent looks at the routines and proposes one. What it sends does nothing
//! until the owner approves it in Switchyard. Core works out from the process who asks, so no
//! session is named here.

use crate::client::{self, CallError};
use crate::commands::Failure;
use crate::plan::{given, usage, INPUT_WAIT};
use clap::Subcommand;
use serde_json::{json, Value};
use std::io::{IsTerminal, Write};
use std::path::Path;
use std::time::Duration;
use switchyard_proto::{
    error_code, METHOD_ROUTINES_CONNECTIONS, METHOD_ROUTINES_LIST, METHOD_ROUTINES_PROPOSE,
};

/// Core may be making a run of a routine, which it finishes first.
const TIMEOUT: Duration = Duration::from_secs(30);
/// A hundred routines with their prompts.
const ANSWER: usize = 8 * 1024 * 1024;

const HOW: &str = "send it as JSON on stdin, for example `yard routine add < routine.json`";

/// What `add` and `change` take, shown by `--help`.
const FORM: &str = "\
The routine is read from stdin as JSON:
  {\"name\": \"Disk watch\", \"prompt\": \"Look at the disks.\",
   \"schedule\": {\"kind\": \"weekly\", \"days\": [\"mon\", \"fri\"], \"times\": [\"09:00\"]},
   \"workspace\": {\"kind\": \"own\"}, \"connections\": []}

schedule   {\"kind\": \"weekly\", \"days\": mon to sun, \"times\": \"HH:MM\"}
           or {\"kind\": \"once\", \"at\": \"2027-01-04T09:00\"}, in the time of this computer
workspace  {\"kind\": \"own\"}: a folder of the routine's own
           {\"kind\": \"folder\", \"path\": PATH}
           {\"kind\": \"worktree\", \"repo_path\": PATH, \"base_branch\": NAME (optional)}
connections  ids from `yard routine connections`
optional     \"agent\": \"claude\" or \"codex\", \"host\", \"remote_control\"

It does nothing until the user approves it in Switchyard.";

#[derive(Subcommand)]
pub enum RoutineCommand {
    /// Print the routines as JSON
    List,
    /// Print the saved connections a routine can name, as JSON: ids, names and kinds
    Connections,
    /// Propose a new routine
    #[command(after_help = FORM)]
    Add,
    /// Propose a change of a routine: send the whole of it as it should be
    #[command(after_help = FORM)]
    Change {
        /// The routine's id, from `yard routine list`
        id: String,
    },
}

/// The answer of Core; None: it has no routines, which was said.
fn ask(
    socket: &Path,
    method: &str,
    params: Value,
    out: &mut dyn Write,
) -> Result<Option<Value>, Failure> {
    match client::call(socket, method, params, TIMEOUT, ANSWER) {
        Ok(answer) => Ok(Some(answer)),
        Err(CallError::Rpc(e)) if e.code == error_code::METHOD_NOT_FOUND => {
            let _ = writeln!(out, "This Switchyard does not have routines");
            Ok(None)
        }
        Err(CallError::Rpc(e)) if e.code == error_code::INVALID_PARAMS => {
            Err(usage(format!("routine not taken: {}", e.message)))
        }
        Err(e) => Err(e.into()),
    }
}

pub fn run(socket: &Path, command: RoutineCommand, out: &mut dyn Write) -> Result<(), Failure> {
    let id = match command {
        RoutineCommand::List => {
            if let Some(answer) = ask(socket, METHOD_ROUTINES_LIST, json!({}), out)? {
                let _ = writeln!(out, "{answer}");
            }
            return Ok(());
        }
        RoutineCommand::Connections => {
            if let Some(answer) = ask(socket, METHOD_ROUTINES_CONNECTIONS, json!({}), out)? {
                let _ = writeln!(out, "{answer}");
            }
            return Ok(());
        }
        RoutineCommand::Add => None,
        RoutineCommand::Change { id } => Some(id),
    };
    let stdin = std::io::stdin();
    let terminal = stdin.is_terminal();
    let routine = given(stdin, terminal, INPUT_WAIT, "routine", HOW)?;
    let params = json!({"id": id, "routine": routine});
    if let Some(answer) = ask(socket, METHOD_ROUTINES_PROPOSE, params, out)? {
        let id = answer["id"].as_str().unwrap_or_default();
        let _ = writeln!(
            out,
            "Proposed, id {id}. It does nothing until the user approves it in Switchyard."
        );
    }
    Ok(())
}
