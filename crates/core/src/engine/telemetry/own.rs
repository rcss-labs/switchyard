//! Whether Claude Code and Codex send their own telemetry, so that Switchyard leaves that out.

// The task of this file and the sender's task remove this.
#![allow(dead_code)]

use super::Leaves;
use std::collections::BTreeMap;
use std::path::Path;
use switchyard_proto::AgentKind;
use switchyard_runner::programs::ProgramFinder;

/// What was found about one tool.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Finding {
    pub sends_itself: bool,
    /// The file or "the environment" and the key, never a value.
    pub why: String,
    pub leaves: Leaves,
}

/// From `~/.claude/settings.json` (its `env`) and Core's own environment.
pub(crate) fn claude(_settings_json: Option<&str>, _env: &BTreeMap<String, String>) -> Finding {
    // Not built yet.
    Finding::default()
}

/// From `[otel]` of `~/.codex/config.toml`.
pub(crate) fn codex(_config_toml: Option<&str>) -> Finding {
    // Not built yet.
    Finding::default()
}

/// The finding after the owner's overrule, a word of `TelemetryOwn`. `agent` says what "leave"
/// means: cost and subagents only for Claude Code.
pub(crate) fn decide(_agent: AgentKind, found: Finding, _overrule: &str) -> Finding {
    // Not built yet.
    found
}

/// Reads the two files where `programs` says the tools keep their things: Claude Code's
/// finding, then Codex's.
pub(crate) fn look(
    _home: &Path,
    _programs: &ProgramFinder,
    _env: &BTreeMap<String, String>,
) -> [Finding; 2] {
    // Not built yet.
    Default::default()
}
