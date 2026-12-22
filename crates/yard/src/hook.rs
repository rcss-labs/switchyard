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
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::Duration;
use switchyard_proto::clock::Moment;
use switchyard_proto::{
    method, HookCheck, HookPermission, HookPermissionVerdict, HookVerdict, PermissionAnswer,
    RuleMode,
};

pub const MAX_STDIN_BYTES: usize = 16 << 20;
const MAX_VERDICT_BYTES: usize = 1 << 20;

#[derive(Debug, Clone, PartialEq)]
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
) -> Result<HookVerdict, String> {
    let input = stdin.and_then(|b| parse_input(&b))?;
    decide_input(input, session, socket, timeout)
}

fn decide_input(
    input: HookInput,
    session: Option<String>,
    socket: Option<&Path>,
    timeout: Duration,
) -> Result<HookVerdict, String> {
    let session_id = session.ok_or("no session id; pass --session or set SWITCHYARD_SESSION_ID")?;
    let socket = socket.ok_or("cannot locate the Core socket")?;
    let request = HookCheck {
        session_id,
        tool_name: input.tool_name,
        tool_input: input.tool_input,
        cwd: input.cwd,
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
        Err(CallError::Timeout | CallError::Stopped) => Err("Core did not answer in time".into()),
        Err(CallError::Unreachable(_)) => Err("Core is unreachable".into()),
        Err(CallError::Protocol(_)) => Err("Core returned an invalid response".into()),
        Err(CallError::Rpc(e)) => Err(format!("Core refused the check: {}", e.message)),
    }
}

fn call_error(e: CallError) -> String {
    match e {
        CallError::Timeout | CallError::Stopped => "Core did not answer in time".into(),
        CallError::Unreachable(_) => "Core is unreachable".into(),
        CallError::Protocol(_) => "Core returned an invalid response".into(),
        CallError::Rpc(e) => format!("Core refused the request: {}", e.message),
    }
}

/// The value, if it comes before `limit` has passed since `started`. The time asleep counts, and a
/// value found after it is too late: the CLI may have gone on without it.
pub fn receive_within<T>(rx: &Receiver<T>, started: Moment, limit: Duration) -> Option<T> {
    loop {
        let left = started.left(limit);
        if left.is_zero() {
            return None;
        }
        match rx.recv_timeout(left.min(Duration::from_millis(250))) {
            Ok(value) => return (!started.left(limit).is_zero()).then_some(value),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return None,
        }
    }
}

/// Waits for the owner's decision (`hook.permission`) until the time given with the start of the
/// hook is over. The wait is Core's; the call itself gets a margin more, so a Core that stops
/// answering ends as an error (a denial), not as a hang.
pub fn wait_for_owner(
    input: &HookInput,
    session: Option<String>,
    socket: Option<&Path>,
    approval_id: Option<String>,
    wait: (Moment, Duration),
) -> Result<HookPermissionVerdict, String> {
    let session_id = session.ok_or("no session id; pass --session or set SWITCHYARD_SESSION_ID")?;
    let socket = socket.ok_or("cannot locate the Core socket")?;
    let (started, limit) = wait;
    // Rounded up, so that the whole wait is asked for at the start.
    let left = started.left(limit) + Duration::from_millis(999);
    let wait = Duration::from_secs(left.as_secs().max(1));
    let request = HookPermission {
        session_id,
        tool_name: input.tool_name.clone(),
        tool_input: input.tool_input.clone(),
        cwd: input.cwd.clone(),
        approval_id,
        wait_seconds: Some(wait.as_secs().min(u64::from(u32::MAX)) as u32),
    };
    let params = serde_json::to_value(&request).unwrap_or(Value::Null);
    let result = client::call(
        socket,
        method::HOOK_PERMISSION,
        params,
        wait + Duration::from_secs(5),
        MAX_VERDICT_BYTES,
    )
    .map_err(call_error)?;
    serde_json::from_value(result).map_err(|_| "Core returned an unreadable answer".to_string())
}

/// The `PermissionRequest` hook (Claude and Codex): the owner's answer, or nothing when the
/// wait ended (the CLI's own dialog then decides), or a denial when anything went wrong.
pub fn permission(
    stdin: Result<Vec<u8>, String>,
    session: Option<String>,
    socket: Option<&Path>,
    wait: (Moment, Duration),
) -> Option<Value> {
    let answer = stdin
        .and_then(|b| parse_input(&b))
        .and_then(|input| wait_for_owner(&input, session, socket, None, wait));
    match answer {
        Ok(v) => permission_output(&v),
        Err(e) => Some(permission_deny_output(&e)),
    }
}

fn permission_decision(decision: Value) -> Value {
    json!({"hookSpecificOutput": {"hookEventName": "PermissionRequest", "decision": decision}})
}

pub fn permission_deny_output(reason: &str) -> Value {
    permission_decision(json!({"behavior": "deny", "message": format!("Switchyard: {reason}")}))
}

/// `None`: print nothing.
pub fn permission_output(verdict: &HookPermissionVerdict) -> Option<Value> {
    match verdict.answer {
        PermissionAnswer::Allow => Some(permission_decision(json!({"behavior": "allow"}))),
        PermissionAnswer::Deny => Some(permission_deny_output(
            verdict
                .message
                .as_deref()
                .filter(|m| !m.trim().is_empty())
                .unwrap_or("the owner denied this"),
        )),
        PermissionAnswer::Undecided => None,
    }
}

/// A Codex `PreToolUse` check that waits: Core's `ask` becomes the owner's decision. Nobody
/// answering in time is a denial that tells the agent to ask again later.
pub fn codex_waiting_outcome(
    input: &HookInput,
    verdict: HookVerdict,
    session: Option<String>,
    socket: Option<&Path>,
    wait: (Moment, Duration),
) -> CodexOutcome {
    if verdict.mode != RuleMode::Ask {
        return codex_outcome(Ok(verdict));
    }
    match wait_for_owner(input, session, socket, verdict.approval_id.clone(), wait) {
        Ok(v) => match v.answer {
            PermissionAnswer::Allow => CodexOutcome {
                stdout: None,
                exit_code: 0,
            },
            PermissionAnswer::Deny => CodexOutcome {
                stdout: Some(deny_output(
                    v.message
                        .as_deref()
                        .filter(|m| !m.trim().is_empty())
                        .unwrap_or("the owner denied this"),
                )),
                exit_code: 0,
            },
            PermissionAnswer::Undecided => CodexOutcome {
                stdout: Some(deny_output("the owner has not answered; ask again later")),
                exit_code: 0,
            },
        },
        Err(e) => CodexOutcome {
            stdout: None,
            exit_code: 2,
        }
        .with_error(&e),
    }
}

/// A whole Codex `PreToolUse` check, waiting for the owner when `wait` is set.
pub fn codex_check(
    stdin: Result<Vec<u8>, String>,
    session: Option<String>,
    socket: Option<&Path>,
    timeout: Duration,
    wait: Option<(Moment, Duration)>,
) -> CodexOutcome {
    let input = match stdin.and_then(|b| parse_input(&b)) {
        Ok(i) => i,
        Err(e) => return codex_outcome(Err(e)),
    };
    let verdict = match decide_input(input.clone(), session.clone(), socket, timeout) {
        Ok(v) => v,
        Err(e) => return codex_outcome(Err(e)),
    };
    match wait {
        Some(wait) => codex_waiting_outcome(&input, verdict, session, socket, wait),
        None => codex_outcome(Ok(verdict)),
    }
}

/// Decides one Claude Code tool call. Never panics and never returns anything but a decision.
pub fn check(
    stdin: Result<Vec<u8>, String>,
    session: Option<String>,
    socket: Option<&Path>,
    timeout: Duration,
) -> Value {
    match decide(stdin, session, socket, timeout) {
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
