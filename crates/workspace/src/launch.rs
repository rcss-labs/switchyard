//! Argv and environment for starting `claude`, `codex` and `opencode` in a terminal.
//!
//! Flags were checked against `claude --help` (2.1.357) and `codex --help`
//! (0.163.0). Nothing here runs a process or builds a shell string.

use crate::{Result, WorkspaceError};
use std::collections::BTreeMap;
use std::path::PathBuf;
use switchyard_proto::AgentKind;

#[derive(Debug, Clone)]
pub struct LaunchSpec {
    pub agent: AgentKind,
    pub cwd: PathBuf,
    /// Switchyard session id. For Claude it must be a UUID and becomes `--session-id`.
    pub session_id: String,
    /// Display name (Claude `-n`).
    pub name: String,
    /// Claude only: `--remote-control=<name>`, so the owner can follow the agent from claude.ai.
    /// The caller leaves it off for a Claude that does not know the flag.
    pub remote_control: bool,
    /// Ask the tool to keep a list of steps: Claude Code by its environment, Codex by `-c`.
    pub step_lists: bool,
    /// What the agent is told beside the owner's words: Claude by `--append-system-prompt`, Codex
    /// by `-c developer_instructions`. The caller leaves it out where the tool would not take it.
    pub instructions: Option<String>,
    /// Codex only: pictures that go with the first message (`--image`).
    pub images: Vec<String>,
    pub first_prompt: Option<String>,
    /// The `yard` that the agent's hooks report to Core with.
    pub yard: String,
    /// Claude only: the file with [`crate::reporting::claude_settings`] (`--settings`).
    pub claude_settings_path: Option<PathBuf>,
    /// What the agent's environment gets besides the owner's own. May hold secrets.
    pub env: BTreeMap<String, String>,
    /// Resume this conversation instead of starting one (`claude --resume`, `codex resume`).
    pub resume: Option<String>,
    /// OpenCode only: the id of the conversation that a new agent gets.
    pub conversation: Option<String>,
    /// Override the executable (defaults to the agent's own name on PATH).
    pub executable: Option<String>,
}

impl LaunchSpec {
    pub fn new(agent: AgentKind, cwd: impl Into<PathBuf>, session_id: impl Into<String>) -> Self {
        Self {
            agent,
            cwd: cwd.into(),
            session_id: session_id.into(),
            name: "Untitled agent".into(),
            remote_control: false,
            step_lists: false,
            instructions: None,
            images: Vec::new(),
            first_prompt: None,
            yard: "yard".into(),
            claude_settings_path: None,
            env: BTreeMap::new(),
            resume: None,
            conversation: None,
            executable: None,
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct Launch {
    pub argv: Vec<String>,
    pub env: BTreeMap<String, String>,
    pub cwd: PathBuf,
}

/// Names only: the prompt is in `argv` and secrets are in `env`.
impl std::fmt::Debug for Launch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Launch")
            .field("program", &self.argv.first())
            .field("env_names", &self.env.keys().collect::<Vec<_>>())
            .field("cwd", &self.cwd)
            .finish_non_exhaustive()
    }
}

/// The server of an OpenCode agent, which `yard run` starts beside the screen. It adds the port.
pub fn opencode_server(program: &str) -> Vec<String> {
    [program, "serve", "--hostname", "127.0.0.1"]
        .map(str::to_string)
        .to_vec()
}

pub fn build(spec: &LaunchSpec) -> Result<Launch> {
    let mut env = spec.env.clone();
    env.insert("SWITCHYARD_SESSION_ID".into(), spec.session_id.clone());

    let mut prompt = spec
        .first_prompt
        .as_deref()
        .filter(|p| !p.trim().is_empty());
    let mut argv = Vec::new();
    match spec.agent {
        AgentKind::Claude => {
            if spec.step_lists {
                env.insert(
                    switchyard_proto::CLAUDE_STEP_LISTS_VARIABLE.into(),
                    "1".into(),
                );
            }
            uuid::Uuid::parse_str(&spec.session_id).map_err(|_| WorkspaceError::Invalid {
                what: "session id",
                reason: "Claude's --session-id needs a UUID".into(),
            })?;
            argv.push(spec.executable.clone().unwrap_or_else(|| "claude".into()));
            match &spec.resume {
                Some(id) => argv.extend(["--resume".into(), id.clone()]),
                // The first conversation has the agent's id; a later one has its own.
                None => {
                    let id = spec.conversation.as_ref().unwrap_or(&spec.session_id);
                    argv.extend(["--session-id".into(), id.clone()]);
                }
            }
            argv.extend(["-n".into(), spec.name.clone()]);
            if spec.remote_control {
                // The name is optional for Claude, so it is joined with `=`: the next argument
                // is never taken as the name, and a name that starts with '-' stays a name.
                argv.push(format!("--remote-control={}", spec.name));
            }
            if let Some(path) = &spec.claude_settings_path {
                argv.extend(["--settings".into(), path.to_string_lossy().into_owned()]);
            }
            if let Some(text) = &spec.instructions {
                argv.extend(["--append-system-prompt".into(), text.clone()]);
            }
        }
        AgentKind::Codex => {
            argv.push(spec.executable.clone().unwrap_or_else(|| "codex".into()));
            argv.extend(["-C".into(), spec.cwd.to_string_lossy().into_owned()]);
            argv.extend(crate::reporting::codex_args(&spec.yard, &spec.session_id));
            if spec.step_lists {
                argv.extend(["-c".into(), "tools.update_plan.enabled=true".into()]);
            }
            if let Some(text) = &spec.instructions {
                let value = crate::reporting::toml_string(text);
                argv.extend(["-c".into(), format!("developer_instructions={value}")]);
            }
            // Joined with `=`: the option takes several values.
            argv.extend(spec.images.iter().map(|i| format!("--image={i}")));
            if let Some(id) = &spec.resume {
                argv.extend(["resume".into(), id.clone()]);
            }
        }
        // The screen alone. A message goes to the server, never on a command line.
        AgentKind::Opencode => {
            prompt = None;
            let conversation = spec.resume.as_ref().or(spec.conversation.as_ref());
            let id = conversation.filter(|id| id.starts_with("ses"));
            let id = id.ok_or_else(|| WorkspaceError::Invalid {
                what: "conversation id",
                reason: "OpenCode's begins with ses".into(),
            })?;
            argv.push(spec.executable.clone().unwrap_or_else(|| "opencode".into()));
            argv.extend(["--session".into(), id.clone()]);
        }
    }
    if let Some(prompt) = prompt {
        // `--` so a prompt starting with '-' is never parsed as a flag.
        argv.push("--".into());
        argv.push(prompt.to_string());
    }
    Ok(Launch {
        argv,
        env,
        cwd: spec.cwd.clone(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const UUID: &str = "6f1c0a52-5d9e-4c1b-9a53-0d4f7e2b8c11";

    #[test]
    fn an_opencode_launch_is_the_screen_of_its_conversation() {
        let mut spec = LaunchSpec::new(AgentKind::Opencode, "/w", UUID);
        assert!(build(&spec).is_err(), "no conversation");
        spec.conversation = Some("ses_1".into());
        spec.first_prompt = Some("hello".into());
        spec.images = vec!["/w/shot.png".into()];
        spec.instructions = Some("told".into());
        let argv = build(&spec).unwrap().argv;
        assert_eq!(argv, ["opencode", "--session", "ses_1"]);
        spec.resume = Some("ses_2".into());
        assert_eq!(build(&spec).unwrap().argv[2], "ses_2");
    }

    #[test]
    fn resuming_swaps_the_session_flag_and_codex_gets_a_resume_subcommand() {
        let mut spec = LaunchSpec::new(AgentKind::Claude, "/w", UUID);
        spec.resume = Some(UUID.into());
        let argv = build(&spec).unwrap().argv;
        assert!(argv.windows(2).any(|w| w == ["--resume", UUID]), "{argv:?}");
        assert!(!argv.contains(&"--session-id".to_string()));

        let mut codex = LaunchSpec::new(AgentKind::Codex, "/w", "any");
        codex.resume = Some("conv-1".into());
        let argv = build(&codex).unwrap().argv;
        assert_eq!(&argv[argv.len() - 2..], ["resume", "conv-1"], "{argv:?}");
    }

    #[test]
    fn claude_launch_uses_session_id_name_and_settings() {
        let mut spec = LaunchSpec::new(AgentKind::Claude, "/w", UUID);
        spec.name = "DO-1 fix".into();
        spec.claude_settings_path = Some("/w/.switchyard/claude-settings.json".into());
        spec.first_prompt = Some("--dangerous look at the brief".into());
        let launch = build(&spec).unwrap();
        assert_eq!(
            launch.argv,
            [
                "claude",
                "--session-id",
                UUID,
                "-n",
                "DO-1 fix",
                "--settings",
                "/w/.switchyard/claude-settings.json",
                "--",
                "--dangerous look at the brief"
            ]
        );
        assert_eq!(launch.env["SWITCHYARD_SESSION_ID"], UUID);
        assert_eq!(launch.cwd, PathBuf::from("/w"));
    }

    #[test]
    fn remote_control_is_one_argument_for_claude_on_start_and_resume_and_never_for_codex() {
        let mut spec = LaunchSpec::new(AgentKind::Claude, "/w", UUID);
        spec.name = "-n fix".into();
        spec.remote_control = true;
        spec.first_prompt = Some("hi".into());
        let argv = build(&spec).unwrap().argv;
        assert_eq!(
            argv[1..],
            [
                "--session-id",
                UUID,
                "-n",
                "-n fix",
                "--remote-control=-n fix",
                "--",
                "hi"
            ]
        );
        spec.resume = Some(UUID.into());
        let argv = build(&spec).unwrap().argv;
        assert!(
            argv.contains(&"--remote-control=-n fix".to_string()),
            "{argv:?}"
        );
        assert!(argv.windows(2).any(|w| w == ["--resume", UUID]), "{argv:?}");

        let mut codex = LaunchSpec::new(AgentKind::Codex, "/w", "id");
        codex.remote_control = true;
        assert!(!build(&codex)
            .unwrap()
            .argv
            .iter()
            .any(|a| a.contains("remote")));
    }

    #[test]
    fn claude_requires_a_uuid_session_id() {
        assert!(build(&LaunchSpec::new(AgentKind::Claude, "/w", "not-a-uuid")).is_err());
    }

    #[test]
    fn codex_launch_sets_cwd_and_the_reporting_hooks_before_the_prompt() {
        let mut spec = LaunchSpec::new(AgentKind::Codex, "/w", UUID);
        spec.yard = "/opt/my tools/yard".into();
        spec.first_prompt = Some("hello".into());
        let argv = build(&spec).unwrap().argv;
        assert_eq!(argv[..3], ["codex", "-C", "/w"]);
        assert_eq!(argv[argv.len() - 2..], ["--", "hello"]);
        assert_eq!(
            argv[3..argv.len() - 2],
            crate::reporting::codex_args("/opt/my tools/yard", UUID)
        );
    }

    #[test]
    fn an_empty_prompt_starts_at_a_blank_terminal() {
        let mut spec = LaunchSpec::new(AgentKind::Codex, "/w", "id");
        spec.first_prompt = Some("   ".into());
        assert!(!build(&spec).unwrap().argv.contains(&"--".to_string()));
    }
}
