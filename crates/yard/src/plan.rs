//! `yard plan`: an agent states what it is going to do and where each step stands. A command, so
//! that it can be told what was wrong. It only informs the owner; no exit code here asks an agent
//! to stop.

use crate::client::{self, CallError};
use crate::commands::{Failure, EXIT_USAGE};
use clap::Subcommand;
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::path::Path;
use std::time::Duration;
use switchyard_proto::{error_code, method, PlanState};

/// An agent does not wait long for this.
const TIMEOUT: Duration = Duration::from_secs(10);
const INPUT: usize = 256 * 1024;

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

fn usage(message: impl Into<String>) -> Failure {
    Failure {
        message: message.into(),
        code: EXIT_USAGE,
    }
}

fn given() -> Result<Value, Failure> {
    let mut input = Vec::new();
    std::io::stdin()
        .take(INPUT as u64 + 1)
        .read_to_end(&mut input)
        .map_err(|e| Failure::new(format!("the plan is not read: {e}")))?;
    if input.len() > INPUT {
        return Err(usage("plan not taken: at most 256 KB"));
    }
    serde_json::from_slice(&input).map_err(|e| usage(format!("plan not taken: not JSON: {e}")))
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
            let params = json!({"session_id": session(flag)?, "plan": given()?});
            if let Some(answer) = ask(socket, method::PLAN_REPORT, params, out)? {
                let steps = answer["steps"].as_u64().unwrap_or_default();
                let _ = writeln!(out, "Plan taken: {steps} steps");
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
