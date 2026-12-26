//! Workspaces for agents: git worktrees, scratch folders, agent
//! launch commands and rule-file discovery.
//!
//! Everything here is synchronous and runs subprocesses with argv only (never a
//! shell string). Async callers should wrap calls in `spawn_blocking`.

pub mod branch;
pub mod branch_facts;
pub mod bundle;
mod bundle_summary;
mod bundle_zip;

pub mod copies;
pub mod git;
pub mod launch;
pub mod logread;
pub mod reporting;
pub mod rules;
pub mod running;
pub mod safeio;

use std::path::PathBuf;

#[derive(Debug, thiserror::Error)]
pub enum WorkspaceError {
    /// A worktree holds work that removing it would lose.
    #[error("{0}")]
    Keeps(String),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("{program} failed: {message}")]
    Command { program: String, message: String },
    #[error("refusing to touch {0}: {1}")]
    Refused(PathBuf, String),
    #[error("worktree {0} has uncommitted changes; use force to remove it")]
    Dirty(PathBuf),
    #[error("destination {0} already exists")]
    DestinationExists(PathBuf),
    /// Something Switchyard cannot do yet, said as it is.
    #[error("{0}")]
    NotYet(&'static str),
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
