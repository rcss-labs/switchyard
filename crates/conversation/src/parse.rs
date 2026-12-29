//! One line of a conversation file of Claude Code or Codex, as search indexes it. Both formats are
//! the tools' own and change between versions: what is not understood is left out. The history
//! reads the same lines in `record`, which keeps what the owner wrote.

use chrono::{DateTime, Utc};
use serde_json::Value;
use switchyard_proto::{AgentKind, MessageKind};

/// No `Debug`: the texts are conversation text.
#[derive(Default, PartialEq)]
pub struct Line {
    /// The id the tool resumes it with.
    pub conversation: Option<String>,
    pub folder: Option<String>,
    /// A name the tool or the owner gave the conversation.
    pub title: Option<String>,
    pub at: Option<DateTime<Utc>>,
    /// The log goes on from another conversation's: its first message is no new task.
    pub forked: bool,
    pub messages: Vec<(MessageKind, String)>,
}

pub fn line(agent: AgentKind, bytes: &[u8]) -> Option<Line> {
    let value: Value = serde_json::from_slice(bytes).ok()?;
    let at = value["timestamp"].as_str().and_then(|t| t.parse().ok());
    let mut out = match agent {
        AgentKind::Claude => claude(&value)?,
        AgentKind::Codex => codex(&value)?,
        // Its conversations are not searched.
        AgentKind::Opencode => return None,
    };
    out.at = at;
    Some(out)
}

fn text(value: &Value) -> Option<String> {
    value.as_str().filter(|s| !s.is_empty()).map(str::to_string)
}

/// Text that the program put into a user message, not the owner.
pub(crate) fn injected(text: &str) -> bool {
    let start = text.trim_start();
    [
        "<command-",
        "<local-command",
        "<task-notification",
        "<bash-",
        "<user-memory",
        "Caveat: ",
        "[Request interrupted",
    ]
    .iter()
    .any(|tag| start.starts_with(tag))
}

fn without_reminders(mut text: String) -> String {
    const OPEN: &str = "<system-reminder";
    const CLOSE: &str = "</system-reminder>";
    while let Some(from) = text.find(OPEN) {
        let to = text[from..]
            .find(CLOSE)
            .map_or(text.len(), |at| from + at + CLOSE.len());
        text.replace_range(from..to, "");
    }
    text
}

/// A tool call as one text: its name and what it was given.
pub(crate) fn call(name: &str, input: &Value) -> String {
    let mut out = name.to_string();
    let parsed;
    let input = match input.as_str() {
        // Codex gives the arguments as JSON in a string.
        Some(s) => match serde_json::from_str::<Value>(s) {
            Ok(value @ Value::Object(_)) => {
                parsed = value;
                &parsed
            }
            _ => input,
        },
        None => input,
    };
    match input {
        Value::String(s) => {
            out.push_str(": ");
            out.push_str(s);
        }
        Value::Object(map) => {
            for value in map.values() {
                let part = match value {
                    Value::String(s) => s.clone(),
                    Value::Null => continue,
                    other => other.to_string(),
                };
                out.push('\n');
                out.push_str(&part);
            }
        }
        _ => {}
    }
    out
}

/// The text of a tool's result: a string, or blocks of text.
pub(crate) fn output(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Array(blocks) => {
            let parts: Vec<&str> = blocks.iter().filter_map(|b| b["text"].as_str()).collect();
            parts.join("\n")
        }
        _ => String::new(),
    }
}

fn claude(value: &Value) -> Option<Line> {
    let mut out = Line {
        conversation: text(&value["sessionId"]),
        folder: text(&value["cwd"]),
        ..Line::default()
    };
    let kind = value["type"].as_str()?;
    match kind {
        "ai-title" => out.title = text(&value["aiTitle"]),
        "custom-title" => out.title = text(&value["customTitle"]),
        "user" | "assistant" => {
            let hidden = [
                "isSidechain",
                "isMeta",
                "isCompactSummary",
                "isVisibleInTranscriptOnly",
            ]
            .iter()
            .any(|flag| value[*flag] == true);
            if hidden {
                return Some(out);
            }
            let content = &value["message"]["content"];
            let said = if kind == "user" {
                MessageKind::Owner
            } else {
                MessageKind::Agent
            };
            let mut words = Vec::new();
            match content {
                Value::String(s) => words.push(s.clone()),
                Value::Array(blocks) => {
                    for block in blocks {
                        match block["type"].as_str() {
                            Some("text") => words.extend(text(&block["text"])),
                            Some("tool_use") => out.messages.push((
                                MessageKind::Command,
                                call(block["name"].as_str().unwrap_or(""), &block["input"]),
                            )),
                            Some("tool_result") => out
                                .messages
                                .push((MessageKind::Output, output(&block["content"]))),
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
            let mut words = words.join("\n");
            if said == MessageKind::Owner {
                words = without_reminders(words);
                if injected(&words) {
                    words.clear();
                }
            }
            if !words.trim().is_empty() {
                out.messages.insert(0, (said, words));
            }
        }
        _ => {}
    }
    Some(out)
}

fn codex(value: &Value) -> Option<Line> {
    let mut out = Line::default();
    let payload = &value["payload"];
    match (value["type"].as_str()?, payload["type"].as_str()) {
        ("session_meta", _) => {
            out.conversation = text(&payload["id"]);
            out.folder = text(&payload["cwd"]);
            out.forked = payload["history_base"].is_object();
        }
        // Its `response_item` twin also carries what Codex itself put before the model.
        ("event_msg", Some("user_message")) => {
            out.messages
                .extend(text(&payload["message"]).map(|t| (MessageKind::Owner, t)));
        }
        ("event_msg", Some("agent_message")) => {
            out.messages
                .extend(text(&payload["message"]).map(|t| (MessageKind::Agent, t)));
        }
        // Codex with a paginated history keeps the words only here.
        ("event_msg", Some("item_completed")) => {
            let item = &payload["item"];
            let said = match item["type"].as_str() {
                Some("UserMessage") => Some(MessageKind::Owner),
                Some("AgentMessage") => Some(MessageKind::Agent),
                _ => None,
            };
            let words = text(&Value::String(output(&item["content"])));
            out.messages.extend(said.zip(words));
        }
        ("response_item", Some("function_call")) => out.messages.push((
            MessageKind::Command,
            call(
                payload["name"].as_str().unwrap_or(""),
                &payload["arguments"],
            ),
        )),
        ("response_item", Some("custom_tool_call")) => out.messages.push((
            MessageKind::Command,
            call(payload["name"].as_str().unwrap_or(""), &payload["input"]),
        )),
        ("response_item", Some("function_call_output" | "custom_tool_call_output")) => {
            out.messages
                .push((MessageKind::Output, output(&payload["output"])));
        }
        _ => {}
    }
    Some(out)
}
