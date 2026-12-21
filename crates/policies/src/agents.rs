//! Generated per-session configuration for Claude Code and Codex, and the hook
//! output each CLI expects.
//!
//! Formats checked against Claude Code 2.1.353 and Codex CLI 0.163.0 documentation and binaries:
//! - Claude: `hooks.<Event>[].{matcher, hooks[]}`; a hook that crashes or times out lets the
//!   call proceed unless it sets `"onFailure": "block"` (2.1.295+); exec form is `command` + `args`.
//!   `matcher: "*"` matches every tool including `mcp__server__tool`.
//! - Codex: hooks come from `[[hooks.PreToolUse]]` in config; only `deny` is supported from a
//!   PreToolUse hook (`ask` marks the hook as failed and the call continues); non-managed hooks
//!   need trust (`--dangerously-bypass-hook-trust` for automation); there is no fail-closed setting.

use std::path::Path;

use serde_json::{json, Value};
use switchyard_proto::model::{PolicyProfile, RuleMode};
use switchyard_proto::rpc::HookVerdict;

/// What a hook process should print and exit with.
#[derive(Debug, Clone, PartialEq)]
pub struct HookOutput {
    /// JSON for stdout; `Value::Null` means print nothing.
    pub stdout: Value,
    pub exit_code: i32,
}

/// Longer than `yard hook check`'s own 5 s deadline, short enough to notice a hang.
const PRE_TOOL_TIMEOUT_SECONDS: u64 = 30;

/// Paths under the home directory an agent must never read (design 9, credentials on disk).
pub(crate) const HOME_SECRET_PATHS: &[(&str, bool)] = &[
    (".aws", false),
    (".ssh", false),
    (".gnupg", false),
    (".kube", false),
    (".azure", false),
    (".docker", false),
    (".password-store", false),
    (".config/op", false),
    (".config/gh", false),
    (".config/gcloud", false),
    (".config/Switchyard", false),
    (".local/share/switchyard", false),
    (".local/share/keyrings", false),
    ("Library/Keychains", false),
    ("Library/Application Support/Switchyard", false),
    (".netrc", true),
    (".git-credentials", true),
    (".npmrc", true),
    (".pypirc", true),
    (".codex/auth.json", true),
    (".claude/.credentials.json", true),
    (".claude.json", true),
];

fn hook_entry(yard: &str, session: &str, verb: &str, fail_closed: bool) -> Value {
    let mut hook = json!({
        "type": "command",
        "command": yard,
        "args": ["hook", verb, "--agent", "claude", "--session", session],
        "timeout": PRE_TOOL_TIMEOUT_SECONDS,
    });
    if fail_closed {
        hook["onFailure"] = json!("block");
        hook["statusMessage"] = json!("Checking Switchyard policy");
    }
    hook
}

/// Settings for `claude --settings <file>` (or `.claude/settings.local.json`) of one session.
///
/// `PreToolUse` covers every tool, MCP tools included, and fails closed. It pre-approves nothing:
/// the hook's own `allow` is the only approval. Credential paths and the guardrail files are
/// also denied as permission rules, which Claude Code evaluates whatever the hook returns.
pub fn claude_settings(
    yard_path: &str,
    session_id: &str,
    _workspace_root: &Path,
    _profile: &PolicyProfile,
) -> Value {
    let event =
        json!([{ "matcher": "*", "hooks": [hook_entry(yard_path, session_id, "event", false)] }]);
    let mut deny: Vec<String> = Vec::new();
    for (path, is_file) in HOME_SECRET_PATHS {
        deny.push(if *is_file {
            format!("Read(~/{path})")
        } else {
            format!("Read(~/{path}/**)")
        });
    }
    deny.extend(
        [
            "Read(**/.env)",
            "Read(**/.env.local)",
            "Read(**/.env.production)",
            "Read(**/.env.development)",
        ]
        .map(String::from),
    );
    for guarded in [
        ".claude/settings*.json",
        ".claude/hooks/**",
        ".codex/**",
        ".switchyard/**",
        "~/.claude/**",
        "~/.codex/**",
    ] {
        deny.push(format!("Edit({guarded})"));
    }
    json!({
        "hooks": {
            "PreToolUse": [{ "matcher": "*", "hooks": [hook_entry(yard_path, session_id, "check", true)] }],
            "PostToolUse": event,
            "UserPromptSubmit": [{ "hooks": [hook_entry(yard_path, session_id, "event", false)] }],
            "Stop": [{ "hooks": [hook_entry(yard_path, session_id, "event", false)] }],
            "Notification": [{ "hooks": [hook_entry(yard_path, session_id, "event", false)] }],
        },
        "permissions": {
            "defaultMode": "default",
            "deny": deny,
            "blockWritesOutsideWorkingDirectories": true,
        },
    })
}

/// How to start `codex` for one session.
#[derive(Debug, Clone, PartialEq)]
pub struct CodexLaunch {
    /// Extra argv for `codex` (profile, working root, hook trust, features).
    pub args: Vec<String>,
    /// Contents of `<CODEX_HOME>/<profile_name>.config.toml`, which `-p <profile_name>` layers on top.
    pub config_toml: String,
    pub profile_name: String,
}

fn toml_string(value: &str) -> String {
    let mut out = String::from("\"");
    for c in value.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn shell_quote(arg: &str) -> String {
    if !arg.is_empty()
        && arg
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_@%+=:,./-".contains(c))
    {
        arg.to_string()
    } else {
        format!("'{}'", arg.replace('\'', "'\\''"))
    }
}

/// Codex has no fail-closed hook setting, so the sandbox does not rely on the hook:
/// a permission profile extending `:workspace` (writes only in the working root), reads of
/// credential locations denied, approvals on request, and no `danger-full-access`.
pub fn codex_config(
    yard_path: &str,
    session_id: &str,
    workspace_root: &Path,
    profile: &PolicyProfile,
    home: &Path,
) -> CodexLaunch {
    let profile_name = format!("switchyard-{}", session_id);
    let command = |verb: &str| {
        format!(
            "{} hook {} --agent codex --session {}",
            shell_quote(yard_path),
            verb,
            shell_quote(session_id)
        )
    };
    let mut toml = String::new();
    toml.push_str("# Generated by Switchyard. Do not edit.\n");
    toml.push_str("approval_policy = \"on-request\"\n");
    toml.push_str("default_permissions = \"switchyard\"\n\n");
    toml.push_str("[permissions.switchyard]\nextends = \":workspace\"\n\n");
    toml.push_str("[permissions.switchyard.filesystem]\n");
    for (p, _) in HOME_SECRET_PATHS {
        let abs = home.join(p);
        toml.push_str(&format!(
            "{} = \"deny\"\n",
            toml_string(&abs.to_string_lossy())
        ));
    }
    toml.push_str("\n[permissions.switchyard.filesystem.\":workspace_roots\"]\n");
    for pattern in [
        "**/.env",
        "**/.env.local",
        "**/.env.production",
        "**/.codex/**",
        "**/.claude/settings*.json",
        "**/.switchyard/**",
    ] {
        toml.push_str(&format!("{} = \"deny\"\n", toml_string(pattern)));
    }
    toml.push_str("\n[permissions.switchyard.network]\nenabled = true\nmode = \"full\"\n\n[permissions.switchyard.network.domains]\n");
    let mut domains: Vec<String> = profile.network_allowlist.clone();
    domains.push("*.amazonaws.com".into());
    for d in domains {
        toml.push_str(&format!("{} = \"allow\"\n", toml_string(&d)));
    }
    for (event, verb, matcher) in [
        ("PreToolUse", "check", Some(".*")),
        ("PostToolUse", "event", Some(".*")),
        ("UserPromptSubmit", "event", None),
        ("Stop", "event", None),
    ] {
        toml.push_str(&format!("\n[[hooks.{event}]]\n"));
        if let Some(m) = matcher {
            toml.push_str(&format!("matcher = {}\n", toml_string(m)));
        }
        toml.push_str(&format!("\n[[hooks.{event}.hooks]]\ntype = \"command\"\n"));
        toml.push_str(&format!(
            "command = {}\ntimeout = {PRE_TOOL_TIMEOUT_SECONDS}\n",
            toml_string(&command(verb))
        ));
        if event == "PreToolUse" {
            toml.push_str("statusMessage = \"Checking Switchyard policy\"\n");
        }
    }
    let args = vec![
        "-p".to_string(),
        profile_name.clone(),
        "-C".to_string(),
        workspace_root.to_string_lossy().to_string(),
        "--enable".to_string(),
        "network_proxy".to_string(),
        "--dangerously-bypass-hook-trust".to_string(),
    ];
    CodexLaunch {
        args,
        config_toml: toml,
        profile_name,
    }
}

fn decision(decision: &str, reason: &str) -> Value {
    json!({
        "hookSpecificOutput": {
            "hookEventName": "PreToolUse",
            "permissionDecision": decision,
            "permissionDecisionReason": reason,
        }
    })
}

/// Claude Code supports all three outcomes. `ask` shows the CLI's own prompt.
pub fn claude_hook_output(verdict: &HookVerdict) -> HookOutput {
    let word = match verdict.mode {
        RuleMode::Allow => "allow",
        RuleMode::Ask => "ask",
        RuleMode::Block => "deny",
    };
    HookOutput {
        stdout: decision(word, &verdict.reason),
        exit_code: 0,
    }
}

/// Codex PreToolUse hooks can only deny. An `ask` verdict becomes a deny that tells the agent
/// to wait for the approval; Core grants it and the agent's retry then passes.
pub fn codex_hook_output(verdict: &HookVerdict) -> HookOutput {
    match verdict.mode {
        RuleMode::Allow => HookOutput { stdout: Value::Null, exit_code: 0 },
        RuleMode::Ask => HookOutput {
            stdout: decision(
                "deny",
                &format!("Needs approval in Switchyard ({}). Wait for the approval, then retry the same call.", verdict.reason),
            ),
            exit_code: 0,
        },
        RuleMode::Block => HookOutput { stdout: decision("deny", &verdict.reason), exit_code: 0 },
    }
}

/// Core could not be reached or answered in time: never fail open.
pub fn claude_unavailable_output(why: &str) -> HookOutput {
    HookOutput {
        stdout: decision(
            "deny",
            &format!("Switchyard policy check unavailable: {why}"),
        ),
        exit_code: 0,
    }
}

pub fn codex_unavailable_output(why: &str) -> HookOutput {
    HookOutput {
        stdout: decision(
            "deny",
            &format!("Switchyard policy check unavailable: {why}"),
        ),
        exit_code: 0,
    }
}
