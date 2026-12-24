//! The hooks with which an agent tells Core what it is doing. They run `yard hook event`, which
//! prints nothing unless the owner answered a question: then Claude's `PermissionRequest` hook
//! gives that answer. Nothing here decides anything by itself. While that hook waits, Claude shows
//! its dialog as always.
//!
//! Checked with Claude Code 2.1.357 and Codex 0.163.0.

use serde_json::{json, Value};
use sha2::{Digest, Sha256};

const TIMEOUT_SECONDS: u64 = 30;
/// Claude's permission hook waits for the owner.
const ANSWER_TIMEOUT_SECONDS: u64 = 24 * 60 * 60;
/// The most that Codex gives its `SessionEnd` and `Interrupt` hooks; it warns about more.
const CODEX_END_TIMEOUT_SECONDS: u64 = 3;

/// Where Codex says that a hook of its command line comes from.
const CODEX_SOURCE: &str = "/<session-flags>/config.toml";

/// Claude's event names; `true`: one for every tool.
const CLAUDE_EVENTS: &[(&str, bool)] = &[
    ("SessionStart", false),
    ("UserPromptSubmit", false),
    ("PostToolUse", true),
    ("PostToolUseFailure", true),
    ("PermissionRequest", true),
    ("Notification", false),
    ("Stop", false),
    ("StopFailure", false),
    ("Interrupt", false),
    ("SessionEnd", false),
    // Only the time of each is kept, for the timeline.
    ("SubagentStart", false),
    ("SubagentStop", false),
    // They confirm a step of the agent's task list.
    ("TaskCreated", false),
    ("TaskCompleted", false),
];

/// Codex's event names, as the setting and as the hook's key spell them. Codex has no
/// `Notification`: `PermissionRequest` says that it asks something in its terminal.
const CODEX_EVENTS: &[(&str, &str, bool)] = &[
    ("SessionStart", "session_start", false),
    ("UserPromptSubmit", "user_prompt_submit", false),
    ("PostToolUse", "post_tool_use", true),
    ("PermissionRequest", "permission_request", true),
    ("Stop", "stop", false),
    ("Interrupt", "interrupt", false),
    ("SessionEnd", "session_end", false),
];

/// The file for `claude --settings`: the owner's own settings apply, plus these hooks.
pub fn claude_settings(yard: &str, session_id: &str) -> Value {
    let mut hooks = serde_json::Map::new();
    for (event, per_tool) in CLAUDE_EVENTS {
        let timeout = match *event {
            "PermissionRequest" => ANSWER_TIMEOUT_SECONDS,
            _ => TIMEOUT_SECONDS,
        };
        let mut entry = json!({"hooks": [{
            "type": "command",
            "command": yard,
            "args": ["hook", "event", "--agent", "claude", "--session", session_id],
            "timeout": timeout,
        }]});
        if *per_tool {
            entry["matcher"] = json!("*");
        }
        hooks.insert(event.to_string(), json!([entry]));
    }
    // It hands the limits of the plan to Core and prints what the owner's own status line
    // prints (`yard statusline`). Claude Code takes one command line, not a program and args.
    let status_line = format!(
        "{} statusline --session {}",
        shell_quote(yard),
        shell_quote(session_id)
    );
    json!({ "hooks": hooks, "statusLine": {"type": "command", "command": status_line} })
}

/// `-c` options for `codex`. They add these hooks to the owner's own for this one start; nothing
/// is written to `~/.codex`.
///
/// Codex runs a hook only when its exact definition is marked as trusted. The last option marks
/// these ones, by their hash, for this start. It says nothing about any other hook: those of the
/// owner and of a repository stay as Codex and the owner decide.
pub fn codex_args(yard: &str, session_id: &str) -> Vec<String> {
    let command = format!(
        "{} hook event --agent codex --session {}",
        shell_quote(yard),
        shell_quote(session_id)
    );
    let mut args = Vec::new();
    let mut trusted = Vec::new();
    for (event, key, per_tool) in CODEX_EVENTS {
        let timeout = match *event {
            "SessionEnd" | "Interrupt" => CODEX_END_TIMEOUT_SECONDS,
            _ => TIMEOUT_SECONDS,
        };
        let matcher = if *per_tool { "matcher=\".*\"," } else { "" };
        args.push("-c".to_string());
        args.push(format!(
            "hooks.{event}=[{{{matcher}hooks=[{{type=\"command\",command={},timeout={timeout}}}]}}]",
            toml_string(&command)
        ));
        trusted.push(format!(
            "\"{CODEX_SOURCE}:{key}:0:0\"={{trusted_hash=\"{}\"}}",
            codex_hash(key, *per_tool, &command, timeout)
        ));
    }
    args.push("-c".to_string());
    args.push(format!("hooks.state={{{}}}", trusted.join(",")));
    args
}

/// How Codex names the exact definition of a hook: SHA-256 of its JSON with sorted keys.
fn codex_hash(event_key: &str, per_tool: bool, command: &str, timeout: u64) -> String {
    // serde_json's map sorts its keys.
    let mut definition = json!({
        "event_name": event_key,
        "hooks": [{"async": false, "command": command, "timeout": timeout, "type": "command"}],
    });
    if per_tool {
        definition["matcher"] = json!(".*");
    }
    let hash = Sha256::digest(definition.to_string());
    let hex: String = hash.iter().map(|b| format!("{b:02x}")).collect();
    format!("sha256:{hex}")
}

pub(crate) fn toml_string(value: &str) -> String {
    // A JSON string is a TOML basic string too, except for DEL.
    Value::from(value).to_string().replace('\u{7f}', "\\u007f")
}

fn shell_quote(arg: &str) -> String {
    let plain = |c: char| c.is_ascii_alphanumeric() || "_@%+=:,./-".contains(c);
    if !arg.is_empty() && arg.chars().all(plain) {
        arg.to_string()
    } else {
        format!("'{}'", arg.replace('\'', "'\\''"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The hashes are what Codex 0.163.0 itself says for these definitions (`hooks/list` of
    /// `codex app-server`).
    #[test]
    fn a_codex_hook_is_named_as_codex_names_it() {
        assert_eq!(
            codex_hash("stop", false, "/x/yard hook event", 30),
            "sha256:4651e2b29d3bb8fc5b11fc272b56343eae2723387df759bc6b6267b8c8db20a9"
        );
        assert_eq!(
            codex_hash("post_tool_use", true, "/x/yard hook event", 30),
            "sha256:ddfbbdabaf63b57e04fe155e2ae811bb431b16538654bc15b3e58245649bbd94"
        );
    }

    #[test]
    fn codex_gets_nothing_but_hooks_and_the_trust_in_exactly_these() {
        let args = codex_args("/opt/my tools/yard", "s-1");
        assert_eq!(args.len(), 2 * (CODEX_EVENTS.len() + 1));
        for (pair, (event, ..)) in args.chunks(2).zip(CODEX_EVENTS) {
            assert_eq!(pair[0], "-c");
            assert!(pair[1].starts_with(&format!("hooks.{event}=[")), "{pair:?}");
            assert!(pair[1].contains("'/opt/my tools/yard' hook event --agent codex --session s-1"));
        }
        let state = args.last().unwrap();
        assert!(state.starts_with("hooks.state={"), "{state}");
        assert_eq!(state.matches("trusted_hash").count(), CODEX_EVENTS.len());
        assert_eq!(state.matches(CODEX_SOURCE).count(), CODEX_EVENTS.len());
    }

    #[test]
    fn claude_gets_nothing_but_hooks_and_the_status_line() {
        let settings = claude_settings("/opt/my tools/yard", "s-1");
        assert_eq!(
            settings["statusLine"],
            json!({"type": "command",
                   "command": "'/opt/my tools/yard' statusline --session s-1"})
        );
        let settings = claude_settings("/opt/yard", "s-1");
        assert_eq!(settings.as_object().unwrap().len(), 2);
        assert_eq!(
            settings["hooks"]["Stop"],
            json!([{"hooks": [{"type": "command", "command": "/opt/yard", "timeout": 30,
                    "args": ["hook", "event", "--agent", "claude", "--session", "s-1"]}]}])
        );
        assert_eq!(settings["hooks"]["PostToolUse"][0]["matcher"], "*");
        // It waits for the owner's click, a day if need be.
        let asks = &settings["hooks"]["PermissionRequest"][0];
        assert_eq!(asks["matcher"], "*");
        assert_eq!(asks["hooks"][0]["timeout"], 86400);
    }
}
