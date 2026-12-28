//! The messages of an OpenCode session, as its server gives them (`GET /api/session/ID/message`),
//! one element of the `data` list at a time.

use crate::{missing, parse, record, text_entry, Entry, Who};
use chrono::{DateTime, Utc};
use serde_json::Value;

/// The entries of one message, in order.
pub fn entries(message: &Value) -> Vec<Entry> {
    let created = time_of(&message["time"]["created"]);
    match message["type"].as_str() {
        Some("user") => {
            let mut out = record::user_text(created, message["text"].as_str().unwrap_or(""));
            out.extend(files(created, &message["files"]));
            out
        }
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

fn files(at: Option<DateTime<Utc>>, files: &Value) -> Vec<Entry> {
    files
        .as_array()
        .into_iter()
        .flatten()
        .map(|file| {
            let picture = file["mime"]
                .as_str()
                .is_some_and(|mime| mime.starts_with("image/"));
            let text = if picture {
                "a picture"
            } else {
                "a part of type file"
            };
            missing(at, text)
        })
        .collect()
}

fn part_entries(part: &Value, at: Option<DateTime<Utc>>) -> Vec<Entry> {
    match part["type"].as_str() {
        Some("text") => text_entry(at, Who::Agent, part["text"].as_str().unwrap_or(""))
            .into_iter()
            .collect(),
        Some("tool") => tool_entries(part, at),
        _ => record::gap(at, part),
    }
}

/// A tool's call, then its output, then what OpenCode shortened and the error of a failed tool.
fn tool_entries(part: &Value, at: Option<DateTime<Utc>>) -> Vec<Entry> {
    let started = time_of(&part["time"]["created"]).or(at);
    let completed = time_of(&part["time"]["completed"]).or(started);
    let state = &part["state"];
    let mut out = vec![Entry {
        at: started,
        who: Who::Command,
        text: parse::call(part["name"].as_str().unwrap_or(""), &state["input"]),
    }];
    if !state["content"].is_null() {
        out.extend(record::output_entries(completed, &state["content"]));
        if state["metadata"]["truncated"] == true {
            out.push(missing(
                completed,
                "the rest of the output, which OpenCode shortened",
            ));
        }
    }
    out.extend(text_entry(
        completed,
        Who::Output,
        state["error"]["message"].as_str().unwrap_or(""),
    ));
    out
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

    #[test]
    fn a_failed_tool_gives_its_error_after_its_content() {
        let message = json!({
            "type": "assistant",
            "time": { "created": 1798492345463_i64 },
            "content": [{
                "type": "tool",
                "name": "shell",
                "state": {
                    "status": "error",
                    "input": { "command": "make" },
                    "content": [{ "type": "text", "text": "partial" }],
                    "error": { "message": "exit 1" }
                }
            }]
        });
        assert_eq!(
            shape(&entries(&message)),
            vec![
                (Who::Command, "shell\nmake"),
                (Who::Output, "partial"),
                (Who::Output, "exit 1"),
            ]
        );
    }

    #[test]
    fn a_picture_in_a_tool_output_and_attached_files_are_named() {
        let user = json!({
            "type": "user",
            "time": { "created": 1798492345463_i64 },
            "text": "See these",
            "files": [
                { "type": "file", "mime": "image/png", "url": "data:image/png;base64,AAAA" },
                { "type": "file", "mime": "application/pdf", "url": "data:application/pdf;base64,AAAA" }
            ]
        });
        assert_eq!(
            shape(&entries(&user)),
            vec![
                (Who::Owner, "See these"),
                (Who::Missing, "a picture"),
                (Who::Missing, "a part of type file"),
            ]
        );
        let tool = json!({
            "type": "assistant",
            "time": { "created": 1798492345463_i64 },
            "content": [{
                "type": "tool",
                "name": "screenshot",
                "state": {
                    "status": "completed",
                    "input": {},
                    "content": [
                        { "type": "image", "data": "AAAA" },
                        { "type": "text", "text": "ok" }
                    ]
                }
            }]
        });
        assert_eq!(
            shape(&entries(&tool)),
            vec![
                (Who::Command, "screenshot"),
                (Who::Missing, "a picture"),
                (Who::Output, "ok"),
            ]
        );
    }

    fn from_millis(millis: i64) -> chrono::DateTime<chrono::Utc> {
        chrono::DateTime::from_timestamp_millis(millis).unwrap()
    }
}
