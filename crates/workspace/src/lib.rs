//! Workspaces for agents: git worktrees, scratch folders, tmux sessions, agent
//! launch commands, state inference and rule-file discovery.
//!
//! Everything here is synchronous and runs subprocesses with argv only (never a
//! shell string). Async callers should wrap calls in `spawn_blocking`.

pub mod git;
pub mod launch;
pub mod project;
pub mod refs;
pub mod rules;
pub mod safegit;
pub mod safeio;
pub mod state;
pub mod tmux;
pub mod view;

#[cfg(test)]
mod hardening_tests;

use std::path::PathBuf;

#[derive(Debug, thiserror::Error)]
pub enum WorkspaceError {
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("{program} failed: {message}")]
    Command { program: String, message: String },
    #[error("path {path} is outside the allowed root {root}")]
    OutsideRoot { path: PathBuf, root: PathBuf },
    #[error("refusing to touch {0}: {1}")]
    Refused(PathBuf, String),
    #[error("repository at {path} has unsafe configuration keys: {keys:?}")]
    UnsafeRepository { path: PathBuf, keys: Vec<String> },
    #[error("worktree {0} has uncommitted changes; use force to remove it")]
    Dirty(PathBuf),
    #[error("destination {0} already exists")]
    DestinationExists(PathBuf),
    #[error("invalid {what}: {reason}")]
    Invalid { what: &'static str, reason: String },
}

pub type Result<T> = std::result::Result<T, WorkspaceError>;

/// Expands a leading `~` or `~/` using `home`.
pub fn expand_tilde(value: &str, home: &std::path::Path) -> PathBuf {
    if value == "~" {
        home.to_path_buf()
    } else if let Some(rest) = value.strip_prefix("~/") {
        home.join(rest)
    } else {
        PathBuf::from(value)
    }
}
