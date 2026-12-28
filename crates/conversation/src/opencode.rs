//! The messages of an OpenCode session, as its server gives them (`GET /api/session/ID/message`),
//! one element of the `data` list at a time.

use crate::{parse, Entry, Who};
use chrono::{DateTime, Utc};
use serde_json::Value;

/// The entries of one message, in order. Reasoning is left out; a part or message that is not
/// known is named as missing.
pub fn entries(message: &Value) -> Vec<Entry> {
    let created = time_of(&message["time"]["created"]);
    match message["type"].as_str() {
        Some("user") => text_entry(created, Who::Owner, &message["text"])
            .into_iter()
            .collect(),
        Some("assistant") => message["content"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|part| part_entries(part, created))
            .collect(),
        Some("idle") => Vec::new(),
        kind => vec![missing(
            created,
            &format!("a message of type {}", kind.unwrap_or("unknown")),
        )],
    }
}

fn part_entries(part: &Value, at: Option<DateTime<Utc>>) -> Vec<Entry> {
    match part["type"].as_str() {
        Some("text") => text_entry(at, Who::Agent, &part["text"])
            .into_iter()
            .collect(),
        Some("tool") => tool_entries(part, at),
        Some("reasoning") => Vec::new(),
        kind => vec![missing(
            at,
            &format!("a part of type {}", kind.unwrap_or("unknown")),
        )],
    }
}

fn tool_entries(part: &Value, at: Option<DateTime<Utc>>) -> Vec<Entry> {
    let started = time_of(&part["time"]["created"]).or(at);
    let state = &part["state"];
    let mut out = vec![Entry {
        at: started,
        who: Who::Command,
        text: parse::call(part["name"].as_str().unwrap_or(""), &state["input"]),
    }];
    if !state["content"].is_null() {
        let completed = time_of(&part["time"]["completed"]).or(started);
        out.push(Entry {
            at: completed,
            who: Who::Output,
            text: parse::output(&state["content"]),
        });
        if state["metadata"]["truncated"] == true {
            out.push(missing(
                completed,
                "the rest of the output, which OpenCode shortened",
            ));
        }
    }
    out
}

fn text_entry(at: Option<DateTime<Utc>>, who: Who, text: &Value) -> Option<Entry> {
    text.as_str()
        .filter(|text| !text.is_empty())
        .map(|text| Entry {
            at,
            who,
            text: text.to_string(),
        })
}

fn missing(at: Option<DateTime<Utc>>, text: &str) -> Entry {
    Entry {
        at,
        who: Who::Missing,
        text: text.to_string(),
    }
}

fn time_of(millis: &Value) -> Option<DateTime<Utc>> {
    DateTime::from_timestamp_millis(millis.as_i64()?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Who;
    use serde_json::json;

    fn recorded() -> Vec<Value> {
        let file: Value =
            serde_json::from_str(include_str!("../tests/fixtures/opencode_messages.json")).unwrap();
        file["data"].as_array().unwrap().clone()
    }

    fn shape(entries: &[Entry]) -> Vec<(Who, &str)> {
        entries
            .iter()
            .map(|entry| (entry.who, entry.text.as_str()))
            .collect()
    }

    #[test]
    fn the_recorded_conversation_is_read() {
        let messages = recorded();
        let read: Vec<Entry> = messages[..4].iter().flat_map(entries).collect();
        let shape = shape(&read);
        assert_eq!(shape.len(), 4, "the idle message gives no entry");
        assert_eq!(shape[0], (Who::Owner, "CASE:shell first message"));
        assert_eq!(shape[1].0, Who::Command);
        assert!(shape[1].1.contains("shell") && shape[1].1.contains("echo trial-shell-ran"));
        assert_eq!(shape[2], (Who::Output, "trial-shell-ran\n"));
        assert_eq!(shape[3], (Who::Agent, "Finished the case shell."));
        assert_eq!(read[2].at, Some(from_millis(1798492345774)));
    }

    #[test]
    fn an_unknown_part_is_named() {
        let message = json!({
            "type": "assistant",
            "time": { "created": 1798492345463_i64 },
            "content": [{ "type": "file", "url": "file:///not/read" }]
        });
        let read = entries(&message);
        assert_eq!(read.len(), 1);
        assert_eq!(read[0].who, Who::Missing);
        assert!(read[0].text.contains("file"));
    }

    #[test]
    fn reasoning_is_left_out() {
        let message = json!({
            "type": "assistant",
            "time": { "created": 1798492345463_i64 },
            "content": [
                { "type": "reasoning", "text": "a thought of the model" },
                { "type": "text", "text": "The answer" }
            ]
        });
        assert_eq!(shape(&entries(&message)), vec![(Who::Agent, "The answer")]);
    }

    #[test]
    fn a_shortened_output_is_said() {
        let message = json!({
            "type": "assistant",
            "time": { "created": 1798492345463_i64 },
            "content": [{
                "type": "tool",
                "name": "shell",
                "time": { "created": 1798492345471_i64, "completed": 1798492345774_i64 },
                "state": {
                    "status": "completed",
                    "input": { "command": "cat big" },
                    "content": [{ "type": "text", "text": "first lines" }],
                    "metadata": { "truncated": true }
                }
            }]
        });
        let read = entries(&message);
        assert_eq!(read.len(), 3);
        assert_eq!(read[1].who, Who::Output);
        assert_eq!(read[2].who, Who::Missing);
    }

    fn from_millis(millis: i64) -> chrono::DateTime<chrono::Utc> {
        chrono::DateTime::from_timestamp_millis(millis).unwrap()
    }
}
