//! `yard telemetry`: what the Settings page "Telemetry" shows, in a terminal.

use crate::client::{self, CallError};
use crate::commands::{Failure, EXIT_FAILURE, EXIT_USAGE};
use clap::Subcommand;
use serde::de::DeserializeOwned;
use serde_json::{json, Value};
use std::io::Write;
use std::path::Path;
use std::time::Duration;
use switchyard_proto::{error_code, method, TelemetryPreview, TelemetryStatus, TelemetryTested};

/// Status and preview are answered by Core itself.
const TIMEOUT: Duration = Duration::from_secs(10);
/// The collector may take a while to answer `test`.
const TEST_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_RESPONSE: usize = 32 << 20;
const NO_TELEMETRY: &str = "This Switchyard has no telemetry.";

#[derive(Subcommand)]
pub enum TelemetryCommand {
    /// Whether it is on, the last send and what each tool sends itself
    Status {
        /// Print the raw JSON
        #[arg(long)]
        json: bool,
    },
    /// Print what would be sent now; nothing is sent
    Preview,
    /// Send one request without data and print what the collector answered
    Test,
}

pub fn run(socket: &Path, command: TelemetryCommand, out: &mut dyn Write) -> Result<(), Failure> {
    match command {
        TelemetryCommand::Status { json } => {
            let value = ask(socket, method::TELEMETRY_STATUS, TIMEOUT)?;
            if json {
                return line(out, &value.to_string());
            }
            let status: TelemetryStatus = parse(value)?;
            write_status(&status, out)
        }
        TelemetryCommand::Preview => {
            let preview: TelemetryPreview =
                parse(ask(socket, method::TELEMETRY_PREVIEW, TIMEOUT)?)?;
            line(out, &preview.body)
        }
        TelemetryCommand::Test => {
            let tested: TelemetryTested =
                parse(ask(socket, method::TELEMETRY_TEST, TEST_TIMEOUT)?)?;
            line(out, &plain(&tested.answer))?;
            if tested.ok {
                Ok(())
            } else {
                Err(Failure {
                    message: "the collector did not take the test".into(),
                    code: EXIT_FAILURE,
                })
            }
        }
    }
}

/// Core's answer to `method`; a Core without telemetry is said so, with exit 2.
fn ask(socket: &Path, method: &str, timeout: Duration) -> Result<Value, Failure> {
    match client::call(socket, method, json!({}), timeout, MAX_RESPONSE) {
        Err(CallError::Rpc(e)) if e.code == error_code::METHOD_NOT_FOUND => Err(Failure {
            message: NO_TELEMETRY.into(),
            code: EXIT_USAGE,
        }),
        answer => Ok(answer?),
    }
}

fn parse<T: DeserializeOwned>(value: Value) -> Result<T, Failure> {
    serde_json::from_value(value)
        .map_err(|e| Failure::new(format!("unexpected answer from Core: {e}")))
}

/// Text from the collector is printed without control characters, so that it cannot move the
/// cursor or change the terminal.
fn plain(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).collect()
}

fn line(out: &mut dyn Write, text: &str) -> Result<(), Failure> {
    writeln!(out, "{text}").map_err(|e| Failure::new(format!("write failed: {e}")))
}

fn write_status(status: &TelemetryStatus, out: &mut dyn Write) -> Result<(), Failure> {
    line(out, &format!("Telemetry: {}", status.state))?;
    if let Some(problem) = &status.problem {
        line(out, &format!("Problem: {}", plain(problem)))?;
    }
    match status.last_sent_at {
        None => line(out, "Last send: none yet")?,
        Some(at) => {
            let names = if status.without_names {
                " (names left out: the request was too large)"
            } else {
                ""
            };
            let answer = status
                .last_answer
                .as_deref()
                .map(|a| format!(", the collector said {}", plain(a)))
                .unwrap_or_default();
            line(
                out,
                &format!("Last send: {at}, {} figures{names}{answer}", status.figures),
            )?;
        }
    }
    if let Some(at) = status.next_try_at {
        line(out, &format!("Next try: {at}"))?;
    }
    if !status.tools.is_empty() {
        line(out, "Tools:")?;
    }
    for tool in &status.tools {
        let agent = serde_json::to_value(tool.agent)
            .ok()
            .and_then(|v| v.as_str().map(str::to_owned))
            .unwrap_or_default();
        let sends = if tool.sends_itself {
            "sends its own"
        } else {
            "does not send its own"
        };
        let leaves = if tool.leaves.is_empty() {
            "nothing".to_string()
        } else {
            tool.leaves.join(", ")
        };
        line(
            out,
            &format!("  {agent}: {sends} ({}); leaves out: {leaves}", tool.why),
        )?;
    }
    Ok(())
}
