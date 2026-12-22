//! Codex refuses a whole config file for one key named twice, and then no agent starts. So the tests
//! get every file through a strict TOML parser, whatever else they look at.
#![allow(dead_code)]

use std::path::Path;
use switchyard_policies::{CodexLaunch, SandboxPaths};
use switchyard_proto::model::PolicyProfile;

fn parsed(launch: CodexLaunch) -> CodexLaunch {
    if let Err(e) = launch.config_toml.parse::<toml::Table>() {
        panic!("Codex cannot read this file: {e}\n{}", launch.config_toml);
    }
    launch
}

pub fn codex_config(
    yard: &str,
    session: &str,
    workspace: &Path,
    profile: &PolicyProfile,
    home: &Path,
    paths: &SandboxPaths,
) -> CodexLaunch {
    parsed(switchyard_policies::codex_config(
        yard, session, workspace, profile, home, paths,
    ))
}

pub fn codex_config_read_only(
    yard: &str,
    session: &str,
    workspace: &Path,
    profile: &PolicyProfile,
    home: &Path,
    paths: &SandboxPaths,
) -> CodexLaunch {
    parsed(switchyard_policies::codex_config_read_only(
        yard, session, workspace, profile, home, paths,
    ))
}
