//! `yard plan`: an agent states what it is going to do and where each step stands. A command, so
//! that it can be told what was wrong. It only informs the owner; no exit code here asks an agent
//! to stop.

use crate::client::{self, CallError};
use crate::commands::{Failure, EXIT_USAGE};
use clap::Subcommand;
use serde_json::{json, Value};
use std::io::{IsTerminal, Read, Write};
use std::path::Path;
use std::time::Duration;
use switchyard_proto::{error_code, method, PlanState};

/// An agent does not wait long for this.
const TIMEOUT: Duration = Duration::from_secs(10);
/// What is read of stdin; Core takes a plan of 1 MB, and this leaves room for its indents.
const INPUT: usize = 2 * 1024 * 1024;
/// How long `set` waits for the whole plan on stdin.
pub(crate) const INPUT_WAIT: Duration = Duration::from_secs(10);
const HOW: &str = "send it as JSON on stdin, for example `yard plan set < plan.json`";

#[derive(Subcommand)]
pub enum PlanCommand {
    /// The whole plan of this agent as JSON on stdin; replaces its earlier one
    Set {
        /// Session id (default: $SWITCHYARD_SESSION_ID)
        #[arg(long)]
        session: Option<String>,
    },
    /// Say where one step stands
    Step {
        id: String,
        /// todo, running, waiting, done, failed or skipped
        #[arg(value_parser = state)]
        state: PlanState,
        #[arg(long)]
        note: Option<String>,
        /// What the step waits for, for example "you" or "review"
        #[arg(long, value_name = "TEXT")]
        waiting_for: Option<String>,
        #[arg(long)]
        session: Option<String>,
    },
    /// Print the plan that Switchyard holds for this agent
    Show {
        #[arg(long)]
        session: Option<String>,
    },
}

fn state(given: &str) -> Result<PlanState, String> {
    serde_json::from_value(Value::from(given))
        .map_err(|_| "one of todo, running, waiting, done, failed, skipped".to_string())
}

pub(crate) fn usage(message: impl Into<String>) -> Failure {
    Failure {
        message: message.into(),
        code: EXIT_USAGE,
    }
}

/// The JSON on `input`, read in a thread of its own: one that never ends is not waited for.
/// `what` is what it is, and `how` how to send it.
pub(crate) fn given(
    input: impl Read + Send + 'static,
    terminal: bool,
    wait: Duration,
    what: &str,
    how: &str,
) -> Result<Value, Failure> {
    if terminal {
        return Err(usage(format!("no {what} given: {how}")));
    }
    let (read, wait_for) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut text = Vec::new();
        let taken = input.take(INPUT as u64 + 1).read_to_end(&mut text);
        let _ = read.send(taken.map(|_| text));
    });
    let input = wait_for
        .recv_timeout(wait)
        .map_err(|_| {
            let seconds = wait.as_secs();
            usage(format!(
                "{what} not taken: stdin did not end within {seconds} seconds; {how}"
            ))
        })?
        .map_err(|e| Failure::new(format!("the {what} is not read: {e}")))?;
    if input.len() > INPUT {
        return Err(usage(format!("{what} not taken: at most 2 MB on stdin")));
    }
    serde_json::from_slice(&input).map_err(|e| usage(format!("{what} not taken: not JSON: {e}")))
}

/// The answer of Core; None: it does not keep plans, which was said.
fn ask(
    socket: &Path,
    method: &str,
    params: Value,
    out: &mut dyn Write,
) -> Result<Option<Value>, Failure> {
    match client::call(socket, method, params, TIMEOUT, 2 * INPUT) {
        Ok(answer) => Ok(Some(answer)),
        Err(CallError::Rpc(e)) if e.code == error_code::METHOD_NOT_FOUND => {
            let _ = writeln!(out, "This Switchyard does not keep plans");
            Ok(None)
        }
        Err(CallError::Rpc(e)) if e.code == error_code::INVALID_PARAMS => {
            let data = e.data.unwrap_or_default();
            Err(usage(
                match (data["path"].as_str(), data["reason"].as_str()) {
                    (Some(""), Some(reason)) => format!("plan not taken: {reason}"),
                    (Some(path), Some(reason)) => format!("plan not taken: {path}: {reason}"),
                    _ => format!("plan not taken: {}", e.message),
                },
            ))
        }
        Err(e) => Err(e.into()),
    }
}

pub fn run(
    socket: &Path,
    command: PlanCommand,
    session: impl Fn(Option<String>) -> Result<String, Failure>,
    out: &mut dyn Write,
) -> Result<(), Failure> {
    match command {
        PlanCommand::Set { session: flag } => {
            let session = session(flag)?;
            let stdin = std::io::stdin();
            let terminal = stdin.is_terminal();
            let plan = given(stdin, terminal, INPUT_WAIT, "plan", HOW)?;
            let params = json!({"session_id": session, "plan": plan});
            if let Some(answer) = ask(socket, method::PLAN_REPORT, params, out)? {
                let steps = answer["steps"].as_u64().unwrap_or_default();
                let _ = match steps {
                    0 => writeln!(out, "No steps: the plan is taken back"),
                    _ => writeln!(out, "Plan taken: {steps} steps"),
                };
            }
        }
        PlanCommand::Step {
            id,
            state,
            note,
            waiting_for,
            session: flag,
        } => {
            let mut params = json!({"session_id": session(flag)?, "id": id, "state": state});
            if let Some(note) = note {
                params["note"] = json!(note);
            }
            if let Some(waiting_for) = waiting_for {
                params["waiting_for"] = json!(waiting_for);
            }
            ask(socket, method::PLAN_STEP, params, out)?;
        }
        PlanCommand::Show { session: flag } => {
            let params = json!({"session_id": session(flag)?});
            if let Some(answer) = ask(socket, method::PLAN_SHOW, params, out)? {
                match &answer["plan"] {
                    Value::Null => {
                        let _ = writeln!(out, "No plan is stated");
                    }
                    plan => {
                        let _ = writeln!(out, "{plan}");
                    }
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Gives nothing and does not end while its sender lives.
    struct Open(std::sync::mpsc::Receiver<()>);

    impl Read for Open {
        fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
            let _ = self.0.recv();
            Ok(0)
        }
    }

    #[test]
    fn a_plan_that_does_not_come_is_not_waited_for() {
        let (held, open) = std::sync::mpsc::channel();
        let failed = given(Open(open), false, Duration::from_millis(10), "plan", HOW).unwrap_err();
        assert_eq!(failed.code, EXIT_USAGE);
        assert!(failed.message.contains("did not end"), "{}", failed.message);
        drop(held);

        let failed = given(std::io::empty(), true, INPUT_WAIT, "plan", HOW).unwrap_err();
        assert_eq!(failed.code, EXIT_USAGE);
        assert!(failed.message.contains("on stdin"), "{}", failed.message);
    }
}
