//! `yard hook check`: Claude Code `PreToolUse` command hook.
//!
//! Input is the CLI's hook JSON on stdin; output is the `hookSpecificOutput` object documented
//! at https://code.claude.com/docs/en/hooks (PreToolUse decision control, verified against the
//! docs for Claude Code 2.1.x): `permissionDecision` is `allow`, `deny` or `ask`.
//!
//! Anything that goes wrong becomes `deny`. Claude Code treats a hook that crashes or times out
//! as "no decision" and carries on, so this code must always print a decision itself.

use crate::client::{self, CallError};
use serde_json::{json, Value};
use std::io::Read;
use std::path::Path;
use std::time::Duration;
use switchyard_proto::{method, HookCheck, HookVerdict, RuleMode};

pub const MAX_STDIN_BYTES: usize = 16 << 20;
const MAX_VERDICT_BYTES: usize = 1 << 20;

#[derive(Debug, PartialEq)]
pub struct HookInput {
    pub tool_name: String,
    pub tool_input: Value,
    pub cwd: Option<String>,
}

/// Fields that carry file content. Policy looks at paths and commands, not at what a Write or
/// Edit puts in a file, so large values are cut to keep the request under Core's line limit.
const CONTENT_FIELDS: [&str; 5] = ["content", "new_string", "old_string", "file_text", "text"];
const MAX_CONTENT_BYTES: usize = 64 * 1024;

fn trim_large_content(input: &mut Value) {
    let Some(map) = input.as_object_mut() else {
        return;
    };
    for key in CONTENT_FIELDS {
        if let Some(Value::String(text)) = map.get_mut(key) {
            if text.len() > MAX_CONTENT_BYTES {
                let mut cut = 256;
                while !text.is_char_boundary(cut) {
                    cut -= 1;
                }
                let total = text.len();
                *text = format!("{}...[{total} bytes, trimmed by yard]", &text[..cut]);
            }
        }
    }
}

pub fn parse_input(bytes: &[u8]) -> Result<HookInput, String> {
    let value: Value =
        serde_json::from_slice(bytes).map_err(|e| format!("hook input is not JSON: {e}"))?;
    let obj = value.as_object().ok_or("hook input is not an object")?;
    let tool_name = obj
        .get("tool_name")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or("hook input has no tool_name")?
        .to_string();
    let mut tool_input = obj
        .get("tool_input")
        .cloned()
        .ok_or("hook input has no tool_input")?;
    trim_large_content(&mut tool_input);
    let cwd = obj.get("cwd").and_then(Value::as_str).map(str::to_string);
    Ok(HookInput {
        tool_name,
        tool_input,
        cwd,
    })
}

fn output(decision: &str, reason: &str) -> Value {
    json!({
        "hookSpecificOutput": {
            "hookEventName": "PreToolUse",
            "permissionDecision": decision,
            "permissionDecisionReason": reason,
        }
    })
}

pub fn deny_output(reason: &str) -> Value {
    output("deny", &format!("Switchyard: {reason}"))
}

pub fn verdict_output(verdict: &HookVerdict) -> Value {
    let reason = format!("Switchyard: {}", verdict.reason);
    match verdict.mode {
        RuleMode::Allow => output("allow", &reason),
        RuleMode::Ask if verdict.no_dialog => output(
            "deny",
            &format!(
                "{reason}. This needs the owner's approval in Switchyard, which was asked for. Do not write it another way: stop and wait until you are told that it was granted, then retry the same call."
            ),
        ),
        RuleMode::Ask => output("ask", &reason),
        RuleMode::Block => output("deny", &reason),
    }
}

/// The answer to Claude's own permission prompt (`PermissionRequest`): yes for what the owner has
/// opened, and nothing otherwise, so that the prompt is shown.
pub fn permission_output(decision: &Result<HookVerdict, String>) -> Option<Value> {
    let verdict = decision.as_ref().ok()?;
    (verdict.mode == RuleMode::Allow && verdict.in_opened_folder).then(|| {
        json!({
            "hookSpecificOutput": {
                "hookEventName": "PermissionRequest",
                "decision": { "behavior": "allow" },
            }
        })
    })
}

/// Reads stdin with a size cap. Over the cap is an error, not a truncation.
pub fn read_stdin_capped(mut input: impl Read) -> Result<Vec<u8>, String> {
    let mut buf = Vec::new();
    (&mut input)
        .take(MAX_STDIN_BYTES as u64 + 1)
        .read_to_end(&mut buf)
        .map_err(|e| format!("could not read hook input: {e}"))?;
    if buf.len() > MAX_STDIN_BYTES {
        return Err("hook input is too large".into());
    }
    Ok(buf)
}

/// Asks Core about one tool call. Every failure is an `Err` with a reason.
pub fn decide(
    stdin: Result<Vec<u8>, String>,
    session: Option<String>,
    socket: Option<&Path>,
    timeout: Duration,
    permission_request: bool,
) -> Result<HookVerdict, String> {
    let input = stdin.and_then(|b| parse_input(&b))?;
    let session_id = session.ok_or("no session id; pass --session or set SWITCHYARD_SESSION_ID")?;
    let socket = socket.ok_or("cannot locate the Core socket")?;
    let request = HookCheck {
        session_id,
        tool_name: input.tool_name,
        tool_input: input.tool_input,
        cwd: input.cwd,
        permission_request,
    };
    let params = serde_json::to_value(&request).unwrap_or(Value::Null);
    match client::call(
        socket,
        method::HOOK_CHECK,
        params,
        timeout,
        MAX_VERDICT_BYTES,
    ) {
        Ok(result) => serde_json::from_value::<HookVerdict>(result)
            .map_err(|_| "Core returned an unreadable verdict".to_string()),
        Err(CallError::Timeout) => Err("Core did not answer in time".into()),
        Err(CallError::Unreachable(_)) => Err("Core is unreachable".into()),
        Err(CallError::Protocol(_)) => Err("Core returned an invalid response".into()),
        Err(CallError::Rpc(e)) => Err(format!("Core refused the check: {}", e.message)),
    }
}

/// Decides one Claude Code tool call. Never panics and never returns anything but a decision.
pub fn check(
    stdin: Result<Vec<u8>, String>,
    session: Option<String>,
    socket: Option<&Path>,
    timeout: Duration,
) -> Value {
    match decide(stdin, session, socket, timeout, false) {
        Ok(verdict) => verdict_output(&verdict),
        Err(e) => deny_output(&e),
    }
}

/// What a Codex hook process should do: print `stdout` (if any) and exit with `exit_code`.
#[derive(Debug, PartialEq)]
pub struct CodexOutcome {
    pub stdout: Option<Value>,
    pub exit_code: i32,
}

/// Codex hooks cannot ask, so `ask` is a deny that tells the agent to wait and retry once the
/// approval is decided. Any error exits 2 (Codex treats that as a block), never 0.
pub fn codex_outcome(decision: Result<HookVerdict, String>) -> CodexOutcome {
    match decision {
        Ok(v) => match v.mode {
            RuleMode::Allow => CodexOutcome { stdout: None, exit_code: 0 },
            RuleMode::Ask => CodexOutcome {
                stdout: Some(output(
                    "deny",
                    &format!(
                        "Switchyard: needs approval ({}). Wait for the approval, then retry the same call.",
                        v.reason
                    ),
                )),
                exit_code: 0,
            },
            RuleMode::Block => CodexOutcome { stdout: Some(deny_output(&v.reason)), exit_code: 0 },
        },
        Err(e) => CodexOutcome { stdout: None, exit_code: 2 }.with_error(&e),
    }
}

impl CodexOutcome {
    fn with_error(self, message: &str) -> Self {
        eprintln!("Switchyard policy check failed: {message}");
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use switchyard_proto::Capability;

    fn verdict(mode: RuleMode) -> HookVerdict {
        HookVerdict {
            mode,
            capability: Capability::AwsRead,
            reason: "because".into(),
            approval_id: None,
            also: Vec::new(),
            no_dialog: false,
            in_opened_folder: false,
        }
    }

    #[test]
    fn verdicts_map_to_claude_code_decisions() {
        let cases = [
            (RuleMode::Allow, "allow"),
            (RuleMode::Ask, "ask"),
            (RuleMode::Block, "deny"),
        ];
        for (mode, want) in cases {
            let out = verdict_output(&verdict(mode));
            assert_eq!(out["hookSpecificOutput"]["hookEventName"], "PreToolUse");
            assert_eq!(out["hookSpecificOutput"]["permissionDecision"], want);
            assert_eq!(
                out["hookSpecificOutput"]["permissionDecisionReason"],
                "Switchyard: because"
            );
            assert_eq!(
                out.as_object().unwrap().len(),
                1,
                "only hookSpecificOutput at top level"
            );
        }
    }

    #[test]
    fn a_question_without_a_dialog_tells_claude_to_wait() {
        let mut v = verdict(RuleMode::Ask);
        v.no_dialog = true;
        let out = verdict_output(&v);
        assert_eq!(out["hookSpecificOutput"]["permissionDecision"], "deny");
        let reason = &out["hookSpecificOutput"]["permissionDecisionReason"];
        assert!(reason.as_str().unwrap().contains("retry the same call"));
    }

    #[test]
    fn claudes_own_prompt_is_only_ever_answered_with_yes_for_an_opened_folder() {
        let mut v = verdict(RuleMode::Allow);
        assert_eq!(permission_output(&Ok(v.clone())), None);
        v.in_opened_folder = true;
        let said = permission_output(&Ok(v.clone())).unwrap();
        assert_eq!(said["hookSpecificOutput"]["decision"]["behavior"], "allow");
        for mode in [RuleMode::Ask, RuleMode::Block] {
            v.mode = mode;
            assert_eq!(permission_output(&Ok(v.clone())), None);
        }
        assert_eq!(permission_output(&Err("Core is unreachable".into())), None);
    }

    #[test]
    fn parses_the_documented_stdin_shape() {
        let stdin = br#"{"session_id":"abc123","hook_event_name":"PreToolUse","cwd":"/w","tool_name":"Bash",
            "tool_input":{"command":"npm test"},"tool_use_id":"toolu_1","permission_mode":"default"}"#;
        let i = parse_input(stdin).unwrap();
        assert_eq!(i.tool_name, "Bash");
        assert_eq!(i.tool_input, json!({"command": "npm test"}));
        assert_eq!(i.cwd.as_deref(), Some("/w"));
    }

    #[test]
    fn rejects_malformed_input() {
        for bad in [
            &b""[..],
            b"null",
            b"[]",
            b"{}",
            br#"{"tool_name":"Bash"}"#,
            br#"{"tool_name":"","tool_input":{}}"#,
            b"\xff",
        ] {
            assert!(
                parse_input(bad).is_err(),
                "{:?}",
                String::from_utf8_lossy(bad)
            );
        }
    }

    #[test]
    fn large_file_content_is_trimmed_so_the_request_fits_but_paths_and_commands_are_kept() {
        let big = "x".repeat(3 << 20);
        let stdin = serde_json::json!({"tool_name": "Write", "tool_input": {"file_path": "/w/a.txt", "content": big}});
        let input = parse_input(stdin.to_string().as_bytes()).unwrap();
        assert_eq!(input.tool_input["file_path"], "/w/a.txt");
        let content = input.tool_input["content"].as_str().unwrap();
        assert!(content.len() < 1024 && content.contains("trimmed by yard"));
        let command = "y".repeat(100 * 1024);
        let stdin = serde_json::json!({"tool_name": "Bash", "tool_input": {"command": command}});
        let input = parse_input(stdin.to_string().as_bytes()).unwrap();
        assert_eq!(
            input.tool_input["command"].as_str().unwrap().len(),
            100 * 1024,
            "commands are never cut"
        );
    }

    #[test]
    fn oversized_stdin_is_an_error() {
        let big = std::io::repeat(b'a').take(MAX_STDIN_BYTES as u64 + 10);
        assert!(read_stdin_capped(big).is_err());
        assert_eq!(read_stdin_capped(&b"abc"[..]).unwrap(), b"abc");
    }
}
