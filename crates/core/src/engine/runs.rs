//! Runs: the CLI processes of agents that are started in a terminal by `yard run`
//! (docs/direct-terminal.md, docs/api.md "Direct terminal").
//!
//! This is the interface the rest of the engine uses. Everything here does nothing, or answers
//! "not running", while the switch (`CoreConfig::direct_terminal`) is off.

use super::*;
use std::time::Instant;

/// Why Core stops a run. It decides what is recorded when the run reports its end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub(crate) enum StopCause {
    /// The session is over (finish, discard) or its folder moves: nothing is recorded.
    Ended,
    /// Another terminal takes the run over.
    TakeOver,
    /// `runs.stop_all`.
    All(switchyard_proto::StopReason),
}

/// What Core knows about a session's CLI process.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)]
pub(crate) enum RunLiveness {
    /// Nothing runs and nothing is offered.
    None,
    /// A launch waits for a terminal to claim it.
    Offered,
    /// Claimed, but the CLI's process has not been reported yet.
    Starting,
    /// The CLI runs since `since`; `heard` once any hook of this run has called.
    Live { since: Instant, heard: bool },
    /// The connection to its `yard run` is gone; it may still be adopted.
    Lost,
}

#[allow(dead_code)]
impl Engine {
    /// The switch: agents run in terminals through `yard run` instead of in tmux.
    pub(crate) fn direct(&self) -> bool {
        self.cfg.direct_terminal
    }

    pub(crate) fn run_liveness(&self, _id: &str) -> RunLiveness {
        RunLiveness::None
    }

    /// Every hook call of an agent goes through here (`hook.check` as `PreToolUse`): it is how
    /// Core knows whether a turn was cut off when the run ends.
    pub(crate) fn note_hook_event(&self, _id: &str, _event: &str) {}

    /// Restarts the CLI with its conversation, in the same terminal when one is live, and `prompt`
    /// as its next message. The launch is built and stored before the running CLI is told to
    /// stop. False when it could not be built (the owner has then been told why); the running
    /// agent is left alone in that case.
    pub(crate) async fn restart_run(&self, _id: &str, _prompt: Option<String>) -> bool {
        false
    }

    /// Stops the session's CLI, withdraws a waiting launch, and returns when the process is gone.
    pub(crate) async fn stop_run(&self, _id: &str, _cause: StopCause) -> Result<(), RpcError> {
        Ok(())
    }
}
