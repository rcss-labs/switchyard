//! The entries of one line of a Claude Code or Codex file, for the history: what the owner wrote,
//! what the agent wrote, its commands and their outputs, in the order of the line, and what the
//! record holds that is not text, named in its place. Search reads the same lines through `parse`,
//! which keeps less and cuts its texts.

use crate::{missing, parse, text_entry, Entry, Who};
use chrono::{DateTime, Utc};
use serde_json::Value;

pub(crate) fn claude(value: &Value) -> Vec<Entry> {
    let at = timestamp(value);
    match value["type"].as_str() {
        Some(kind @ ("user" | "assistant")) => {
            if hidden(value) {
                return Vec::new();
            }
            let owner = kind == "user";
            match &value["message"]["content"] {
                Value::String(text) => said(owner, at, text),
                Value::Array(blocks) => blocks
                    .iter()
                    .flat_map(|block| claude_block(owner, at, block))
                    .collect(),
                _ => Vec::new(),
            }
        }
        Some("attachment") => queued(at, &value["attachment"]),
        _ => Vec::new(),
    }
}

pub(crate) fn codex(value: &Value) -> Vec<Entry> {
    let at = timestamp(value);
    let payload = &value["payload"];
    match (value["type"].as_str(), payload["type"].as_str()) {
        (Some("event_msg"), Some("user_message")) => {
            let mut out = user_text(at, payload["message"].as_str().unwrap_or(""));
            for key in ["images", "local_images"] {
                out.extend(
                    payload[key]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(|_| missing(at, "a picture")),
                );
            }
            out
        }
        (Some("event_msg"), Some("agent_message")) => {
            text_entry(at, Who::Agent, payload["message"].as_str().unwrap_or(""))
                .into_iter()
                .collect()
        }
        // Codex with a paginated history keeps the words only here.
        (Some("event_msg"), Some("item_completed")) => completed_item(at, &payload["item"]),
        (Some("response_item"), Some("function_call")) => {
            vec![call_entry(at, payload, "arguments")]
        }
        (Some("response_item"), Some("custom_tool_call")) => {
            vec![call_entry(at, payload, "input")]
        }
        (Some("response_item"), Some("function_call_output" | "custom_tool_call_output")) => {
            output_entries(at, &payload["output"])
        }
        // Its words are read from the events.
        (Some("response_item"), Some("message")) => Vec::new(),
        (Some("response_item"), _) => gap(at, payload),
        _ => Vec::new(),
    }
}

fn completed_item(at: Option<DateTime<Utc>>, item: &Value) -> Vec<Entry> {
    match item["type"].as_str() {
        Some("UserMessage") => {
            let mut out = user_text(at, &parse::output(&item["content"]));
            let pictures = item["content"].as_array().into_iter().flatten();
            out.extend(
                pictures
                    .filter(|block| matches!(block["type"].as_str(), Some("image" | "local_image")))
                    .map(|_| missing(at, "a picture")),
            );
            out
        }
        Some("AgentMessage") => text_entry(at, Who::Agent, &parse::output(&item["content"]))
            .into_iter()
            .collect(),
        _ => Vec::new(),
    }
}

pub(crate) fn call_entry(at: Option<DateTime<Utc>>, call: &Value, input_key: &str) -> Entry {
    Entry {
        at,
        who: Who::Command,
        text: parse::call(call["name"].as_str().unwrap_or(""), &call[input_key]),
    }
}

/// Output blocks: their text is one output, and what is not text is named in its place.
pub(crate) fn output_entries(at: Option<DateTime<Utc>>, content: &Value) -> Vec<Entry> {
    match content {
        Value::String(text) => text_entry(at, Who::Output, text).into_iter().collect(),
        Value::Array(blocks) => {
            let mut out = Vec::new();
            let mut text: Vec<&str> = Vec::new();
            for block in blocks {
                match block["text"].as_str() {
                    Some(part) => text.push(part),
                    None => {
                        out.extend(text_entry(at, Who::Output, &text.join("\n")));
                        text.clear();
                        out.extend(gap(at, block));
                    }
                }
            }
            out.extend(text_entry(at, Who::Output, &text.join("\n")));
            out
        }
        _ => Vec::new(),
    }
}

/// What a block holds that is not text: a picture is named by its place; reasoning is left out.
pub(crate) fn gap(at: Option<DateTime<Utc>>, block: &Value) -> Vec<Entry> {
    match block["type"].as_str() {
        Some("thinking" | "redacted_thinking" | "reasoning") => Vec::new(),
        // What Codex keeps to undo changes; nothing was said in it.
        Some("ghost_snapshot") => Vec::new(),
        Some("image" | "input_image") => vec![missing(at, "a picture")],
        Some(kind) => vec![missing(at, &format!("a part of type {kind}"))],
        None => vec![missing(at, "a part of unknown type")],
    }
}

fn claude_block(owner: bool, at: Option<DateTime<Utc>>, block: &Value) -> Vec<Entry> {
    match block["type"].as_str() {
        Some("text") => said(owner, at, block["text"].as_str().unwrap_or("")),
        Some("tool_use") => vec![Entry {
            at,
            who: Who::Command,
            text: parse::call(block["name"].as_str().unwrap_or(""), &block["input"]),
        }],
        Some("tool_result") => output_entries(at, &block["content"]),
        _ => gap(at, block),
    }
}

fn said(owner: bool, at: Option<DateTime<Utc>>, text: &str) -> Vec<Entry> {
    if owner {
        user_text(at, text)
    } else {
        text_entry(at, Who::Agent, text).into_iter().collect()
    }
}

/// What the owner typed, or what the tools put in the same message: a command and its arguments
/// are one message, a bash command is a command with its output, and the rest the tools put in is
/// left out.
pub(crate) fn user_text(at: Option<DateTime<Utc>>, text: &str) -> Vec<Entry> {
    let cleaned = strip_reminders(text);
    let start = cleaned.trim_start();
    if start.starts_with("<command-name>") {
        let name = between(start, "command-name").unwrap_or("").trim();
        let args = between(start, "command-args").unwrap_or("").trim();
        let whole = if args.is_empty() {
            name.to_string()
        } else {
            format!("{name} {args}")
        };
        return text_entry(at, Who::Owner, &whole).into_iter().collect();
    }
    if start.starts_with("<bash-") {
        let mut out = Vec::new();
        if let Some(input) = between(start, "bash-input") {
            out.extend(text_entry(at, Who::Command, input));
        }
        let outputs: Vec<&str> = ["bash-stdout", "bash-stderr"]
            .iter()
            .filter_map(|tag| between(start, tag))
            .filter(|text| !text.trim().is_empty())
            .collect();
        out.extend(text_entry(at, Who::Output, &outputs.join("\n")));
        return out;
    }
    if parse::injected(start) {
        return Vec::new();
    }
    text_entry(at, Who::Owner, &cleaned).into_iter().collect()
}

/// A message typed while Claude worked is the owner's; what a subagent or task reported is output.
fn queued(at: Option<DateTime<Utc>>, attachment: &Value) -> Vec<Entry> {
    if attachment["type"].as_str() != Some("queued_command") {
        return Vec::new();
    }
    let prompt = &attachment["prompt"];
    let text = match prompt {
        Value::String(text) => text.clone(),
        Value::Array(blocks) => blocks
            .iter()
            .filter_map(|block| block["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    };
    let typed =
        attachment["commandMode"].as_str() == Some("prompt") && attachment["humanTurn"] == true;
    let main: Vec<Entry> = if typed {
        user_text(at, &text)
    } else {
        text_entry(at, Who::Output, &text).into_iter().collect()
    };
    let gaps = prompt
        .as_array()
        .into_iter()
        .flatten()
        .filter(|block| !block["text"].is_string())
        .flat_map(|block| gap(at, block));
    main.into_iter().chain(gaps).collect()
}

fn hidden(value: &Value) -> bool {
    [
        "isSidechain",
        "isMeta",
        "isCompactSummary",
        "isVisibleInTranscriptOnly",
    ]
    .iter()
    .any(|flag| value[*flag] == true)
}

fn timestamp(value: &Value) -> Option<DateTime<Utc>> {
    value["timestamp"].as_str().and_then(|t| t.parse().ok())
}

/// The text between an open and a close tag, when both are there.
fn between<'a>(text: &'a str, tag: &str) -> Option<&'a str> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let from = text.find(open.as_str())? + open.len();
    let to = from + text[from..].find(close.as_str())?;
    Some(&text[from..to])
}

/// Cuts the system reminders that are closed; an open one is the owner's text.
fn strip_reminders(text: &str) -> String {
    const OPEN: &str = "<system-reminder";
    const CLOSE: &str = "</system-reminder>";
    let mut out = String::new();
    let mut rest = text;
    while let Some(from) = rest.find(OPEN) {
        let Some(length) = rest[from..].find(CLOSE) else {
            break;
        };
        out.push_str(&rest[..from]);
        rest = &rest[from + length + CLOSE.len()..];
    }
    out.push_str(rest);
    out
}
