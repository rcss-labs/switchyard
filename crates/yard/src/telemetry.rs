//! `yard telemetry`: what the Settings page "Telemetry" shows, in a terminal.

use crate::commands::Failure;
use clap::Subcommand;
use std::io::Write;
use std::path::Path;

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

pub fn run(
    _socket: &Path,
    _command: TelemetryCommand,
    _out: &mut dyn Write,
) -> Result<(), Failure> {
    // Not built yet.
    Ok(())
}
