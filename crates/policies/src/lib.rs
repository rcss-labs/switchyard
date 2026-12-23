//! Switchyard policy engine: decides whether an agent's tool call is allowed, asked or blocked.
//!
//! The design stance is fail-closed: anything not understood is `ask`, and a handful of
//! actions (credential theft, tampering with the guardrails, protected pushes, `terraform apply`)
//! are blocks that no override or grant can lift. See `docs/design.md` section 8.

mod agents;
mod classify;
mod commands;
mod engine;
mod evaluate;
mod folders;
mod gitfiles;
mod gitplaces;
mod paths;
mod profile;
mod shell;

pub use agents::{
    claude_hook_output, claude_launch_args, claude_settings, claude_unavailable_output,
    codex_config, codex_config_read_only, codex_hook_output, codex_unavailable_output,
    git_common_dir, known_gaps, runner_dirs, ClaudeLaunchOptions, CodexLaunch, HookOutput,
    OpenedFolder, ProjectConfig, SandboxPaths, SandboxPlatform, UNPINNABLE_CLAUDE_KEYS,
};
pub use classify::{classify, writes_only_in_opened, Classified, Context, Floor};
pub use evaluate::{decide, evaluate, Grant};
pub use folders::{
    about_folder, folder_candidates, is_own_place, is_whole_computer, leads_to, visible,
};
pub use gitfiles::GitDirs;
pub use gitplaces::{git_places, outside_git_record, own_git_dirs, GitPlaces};
pub use paths::{mountable_places, protected_link_targets, Access};
pub use profile::{balanced_profile, validate_overrides, PolicyError};
