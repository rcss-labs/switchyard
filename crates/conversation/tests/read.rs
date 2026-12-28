//! What `read` gives of invented conversation lines.

use std::io::Cursor;
use switchyard_conversation::{read, Entry, Who, LINE_BYTES};
use switchyard_proto::AgentKind;

fn read_all(agent: AgentKind, bytes: &[u8]) -> Vec<Entry> {
    let mut entries = Vec::new();
    read(agent, Cursor::new(bytes), &mut |entry| entries.push(entry)).unwrap();
    entries
}

fn shape(entries: &[Entry]) -> Vec<(Who, &str)> {
    entries
        .iter()
        .map(|entry| (entry.who, entry.text.as_str()))
        .collect()
}

#[test]
fn claude_messages_calls_and_output_come_in_order() {
    let file = concat!(
        r#"{"type":"user","sessionId":"s1","timestamp":"2026-12-28T09:12:03Z","message":{"role":"user","content":"Fix the login timeout"}}"#,
        "\n",
        r#"{"type":"assistant","timestamp":"2026-12-28T09:12:05Z","message":{"role":"assistant","content":[{"type":"text","text":"Looking at it."},{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"ls"}}]}}"#,
        "\n",
        r#"{"type":"user","timestamp":"2026-12-28T09:12:06Z","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","content":"a.txt"}]}}"#,
        "\n",
        r#"{"type":"assistant","timestamp":"2026-12-28T09:12:07Z","message":{"role":"assistant","content":[{"type":"text","text":"Done."}]}}"#,
        "\n",
    );
    let entries = read_all(AgentKind::Claude, file.as_bytes());
    assert_eq!(
        shape(&entries),
        vec![
            (Who::Owner, "Fix the login timeout"),
            (Who::Agent, "Looking at it."),
            (Who::Command, "Bash\nls"),
            (Who::Output, "a.txt"),
            (Who::Agent, "Done."),
        ]
    );
    assert_eq!(entries[0].at, Some("2026-12-28T09:12:03Z".parse().unwrap()));
}

#[test]
fn what_the_tool_put_in_is_left_out() {
    let file = concat!(
        r#"{"type":"user","isMeta":true,"timestamp":"2026-12-28T09:12:03Z","message":{"role":"user","content":"Caveat: written by the tool"}}"#,
        "\n",
        r#"{"type":"user","timestamp":"2026-12-28T09:12:04Z","message":{"role":"user","content":"<system-reminder>Plan mode is on</system-reminder>Real question"}}"#,
        "\n",
        r#"{"type":"user","timestamp":"2026-12-28T09:12:05Z","message":{"role":"user","content":"<command-name>/clear</command-name>"}}"#,
        "\n",
    );
    let entries = read_all(AgentKind::Claude, file.as_bytes());
    assert_eq!(shape(&entries), vec![(Who::Owner, "Real question")]);
}

#[test]
fn an_image_block_is_named() {
    let file = concat!(
        r#"{"type":"user","timestamp":"2026-12-28T09:12:03Z","message":{"role":"user","content":[{"type":"text","text":"See this"},{"type":"image","source":{"type":"base64","data":"AAAA"}}]}}"#,
        "\n",
    );
    let entries = read_all(AgentKind::Claude, file.as_bytes());
    assert_eq!(
        shape(&entries),
        vec![(Who::Owner, "See this"), (Who::Missing, "a picture")]
    );
}

#[test]
fn a_line_that_is_no_json_is_marked_and_the_rest_is_read() {
    let file = concat!(
        r#"{"type":"user","message":{"role":"user","content":"Before"}}"#,
        "\n",
        "this line is not json\n",
        r#"{"type":"user","message":{"role":"user","content":"After"}}"#,
        "\n",
    );
    let entries = read_all(AgentKind::Claude, file.as_bytes());
    assert_eq!(
        shape(&entries),
        vec![
            (Who::Owner, "Before"),
            (Who::Missing, "a line that could not be understood"),
            (Who::Owner, "After"),
        ]
    );
}

#[test]
fn a_line_over_the_limit_is_marked_without_being_kept() {
    let long = format!(
        r#"{{"type":"user","message":{{"role":"user","content":"{}"}}}}"#,
        "x".repeat(LINE_BYTES)
    );
    let file = format!(
        "{long}\n{}\n",
        r#"{"type":"user","message":{"role":"user","content":"After"}}"#
    );
    let entries = read_all(AgentKind::Claude, file.as_bytes());
    assert_eq!(
        shape(&entries),
        vec![
            (Who::Missing, "a line longer than 8 MB"),
            (Who::Owner, "After"),
        ]
    );
}

#[test]
fn a_last_line_without_an_end_is_left_out() {
    let file = concat!(
        r#"{"type":"user","message":{"role":"user","content":"Before"}}"#,
        "\n",
        r#"{"type":"user","message":{"role":"user","content":"Half"#,
    );
    let entries = read_all(AgentKind::Claude, file.as_bytes());
    assert_eq!(shape(&entries), vec![(Who::Owner, "Before")]);
}

#[test]
fn codex_messages_calls_and_output_come_in_order() {
    let file = concat!(
        r#"{"timestamp":"2026-12-28T10:00:00Z","type":"session_meta","payload":{"id":"c1","cwd":"/work"}}"#,
        "\n",
        r#"{"timestamp":"2026-12-28T10:00:01Z","type":"event_msg","payload":{"type":"user_message","message":"List the files"}}"#,
        "\n",
        r#"{"timestamp":"2026-12-28T10:00:02Z","type":"response_item","payload":{"type":"function_call","name":"shell","arguments":"{\"cmd\":\"ls\"}"}}"#,
        "\n",
        r#"{"timestamp":"2026-12-28T10:00:03Z","type":"response_item","payload":{"type":"function_call_output","output":"a.txt"}}"#,
        "\n",
        r#"{"timestamp":"2026-12-28T10:00:04Z","type":"event_msg","payload":{"type":"agent_message","message":"There is a.txt."}}"#,
        "\n",
    );
    let entries = read_all(AgentKind::Codex, file.as_bytes());
    assert_eq!(
        shape(&entries),
        vec![
            (Who::Owner, "List the files"),
            (Who::Command, "shell\nls"),
            (Who::Output, "a.txt"),
            (Who::Agent, "There is a.txt."),
        ]
    );
}

#[test]
fn a_text_longer_than_the_index_keeps_is_read_whole() {
    let words = "y".repeat(70 * 1024);
    let line = format!(r#"{{"type":"user","message":{{"role":"user","content":"{words}"}}}}"#);
    let file = format!("{line}\n");
    let entries = read_all(AgentKind::Claude, file.as_bytes());
    assert_eq!(shape(&entries), vec![(Who::Owner, words.as_str())]);
}
