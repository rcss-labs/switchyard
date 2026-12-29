//! What `read` gives of invented conversation lines.

use std::io::Cursor;
use switchyard_conversation::{parse, read, Entry, Who, LINE_BYTES};
use switchyard_proto::{AgentKind, MessageKind};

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
        r#"{"type":"user","timestamp":"2026-12-28T09:12:05Z","message":{"role":"user","content":"<local-command-stdout>done</local-command-stdout>"}}"#,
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

const CUT_LAST_LINE: &str = concat!(
    r#"{"type":"user","message":{"role":"user","content":"Before"}}"#,
    "\n",
    r#"{"type":"user","message":{"role":"user","content":"Half"#,
);

#[test]
fn a_last_line_without_an_end_is_named() {
    let entries = read_all(AgentKind::Claude, CUT_LAST_LINE.as_bytes());
    assert_eq!(
        shape(&entries),
        vec![
            (Who::Owner, "Before"),
            (Who::Missing, "a line that could not be understood"),
        ]
    );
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

#[test]
fn a_picture_in_a_tool_result_is_named_in_its_place() {
    let file = concat!(
        r#"{"type":"user","timestamp":"2026-12-28T09:12:03Z","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","content":[{"type":"text","text":"before"},{"type":"image","source":{"type":"base64","data":"AAAA"}},{"type":"text","text":"after"}]},{"type":"text","text":"Thanks"}]}}"#,
        "\n",
    );
    let entries = read_all(AgentKind::Claude, file.as_bytes());
    assert_eq!(
        shape(&entries),
        vec![
            (Who::Output, "before"),
            (Who::Missing, "a picture"),
            (Who::Output, "after"),
            (Who::Owner, "Thanks"),
        ]
    );
}

#[test]
fn a_picture_in_a_codex_message_is_named() {
    let file = concat!(
        r#"{"timestamp":"2026-12-28T10:00:01Z","type":"event_msg","payload":{"type":"user_message","message":"Look at this","images":["data:image/png;base64,AAAA"]}}"#,
        "\n",
    );
    let entries = read_all(AgentKind::Codex, file.as_bytes());
    assert_eq!(
        shape(&entries),
        vec![(Who::Owner, "Look at this"), (Who::Missing, "a picture")]
    );
}

#[test]
fn what_the_owner_typed_while_claude_worked_is_kept() {
    let file = concat!(
        r#"{"type":"attachment","timestamp":"2026-12-28T09:12:03Z","attachment":{"type":"queued_command","commandMode":"prompt","humanTurn":true,"prompt":"also check the tests"}}"#,
        "\n",
        r#"{"type":"attachment","timestamp":"2026-12-28T09:12:04Z","attachment":{"type":"queued_command","commandMode":"task-notification","prompt":[{"type":"text","text":"Task 1 finished"}]}}"#,
        "\n",
    );
    let entries = read_all(AgentKind::Claude, file.as_bytes());
    assert_eq!(
        shape(&entries),
        vec![
            (Who::Owner, "also check the tests"),
            (Who::Output, "Task 1 finished")
        ]
    );
}

#[test]
fn a_command_keeps_its_arguments_and_bash_its_input_and_output() {
    let file = concat!(
        r#"{"type":"user","timestamp":"2026-12-28T09:12:03Z","message":{"role":"user","content":"<command-name>/x</command-name><command-message>x</command-message><command-args>fix the login</command-args>"}}"#,
        "\n",
        r#"{"type":"user","timestamp":"2026-12-28T09:12:04Z","message":{"role":"user","content":"<command-name>/clear</command-name><command-message>clear</command-message><command-args></command-args>"}}"#,
        "\n",
        r#"{"type":"user","timestamp":"2026-12-28T09:12:05Z","message":{"role":"user","content":"<bash-input>ls</bash-input>"}}"#,
        "\n",
        r#"{"type":"user","timestamp":"2026-12-28T09:12:06Z","message":{"role":"user","content":"<bash-stdout>a.txt</bash-stdout><bash-stderr></bash-stderr>"}}"#,
        "\n",
    );
    let entries = read_all(AgentKind::Claude, file.as_bytes());
    assert_eq!(
        shape(&entries),
        vec![
            (Who::Owner, "/x fix the login"),
            (Who::Owner, "/clear"),
            (Who::Command, "ls"),
            (Who::Output, "a.txt"),
        ]
    );
}

#[test]
fn text_beside_an_interruption_stays_and_an_open_reminder_is_the_owners() {
    let file = concat!(
        r#"{"type":"user","timestamp":"2026-12-28T09:12:03Z","message":{"role":"user","content":[{"type":"text","text":"[Request interrupted by user]"},{"type":"text","text":"Use the other file"}]}}"#,
        "\n",
        r#"{"type":"user","timestamp":"2026-12-28T09:12:04Z","message":{"role":"user","content":"Real <system-reminder>not closed"}}"#,
        "\n",
    );
    let entries = read_all(AgentKind::Claude, file.as_bytes());
    assert_eq!(
        shape(&entries),
        vec![
            (Who::Owner, "Use the other file"),
            (Who::Owner, "Real <system-reminder>not closed"),
        ]
    );
}

#[test]
fn the_blocks_of_a_line_keep_their_order() {
    let file = concat!(
        r#"{"type":"assistant","timestamp":"2026-12-28T09:12:05Z","message":{"role":"assistant","content":[{"type":"text","text":"First"},{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"ls"}},{"type":"text","text":"Then"}]}}"#,
        "\n",
    );
    let entries = read_all(AgentKind::Claude, file.as_bytes());
    assert_eq!(
        shape(&entries),
        vec![
            (Who::Agent, "First"),
            (Who::Command, "Bash\nls"),
            (Who::Agent, "Then"),
        ]
    );
}

#[test]
fn a_line_of_only_spaces_gives_nothing() {
    let file = concat!(
        "   \n",
        r#"{"type":"user","message":{"role":"user","content":"Before"}}"#,
        "\n",
    );
    let entries = read_all(AgentKind::Claude, file.as_bytes());
    assert_eq!(shape(&entries), vec![(Who::Owner, "Before")]);
}

/// Codex 0.163.0 keeps the words only as completed items.
#[test]
fn the_words_of_a_paginated_codex_log_are_read() {
    let file = concat!(
        r#"{"timestamp":"2026-12-29T01:26:37Z","type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"fix it"}]}}"#,
        "\n",
        r#"{"timestamp":"2026-12-29T01:26:37Z","type":"event_msg","payload":{"type":"item_completed","item":{"type":"UserMessage","content":[{"type":"text","text":"fix it"},{"type":"local_image","path":"/x.png"}]}}}"#,
        "\n",
        r#"{"timestamp":"2026-12-29T01:26:38Z","type":"event_msg","payload":{"type":"item_completed","item":{"type":"AgentMessage","content":[{"type":"Text","text":"fixed"}]}}}"#,
        "\n",
        r#"{"timestamp":"2026-12-29T01:26:39Z","type":"event_msg","payload":{"type":"item_completed","item":{"type":"CommandExecution"}}}"#,
        "\n",
    );
    let entries = read_all(AgentKind::Codex, file.as_bytes());
    assert_eq!(
        shape(&entries),
        vec![
            (Who::Owner, "fix it"),
            (Who::Missing, "a picture"),
            (Who::Agent, "fixed"),
        ]
    );
}

#[test]
fn a_codex_item_of_an_unknown_kind_is_named() {
    let item = |kind: &str| {
        format!("{{\"type\":\"response_item\",\"payload\":{{\"type\":\"{kind}\"}}}}\n")
    };
    let file: String = [
        "message",
        "local_shell_call",
        "ghost_snapshot",
        "reasoning",
        "web_search_call",
    ]
    .map(item)
    .concat();
    let entries = read_all(AgentKind::Codex, file.as_bytes());
    assert_eq!(
        shape(&entries),
        vec![
            (Who::Missing, "a part of type local_shell_call"),
            (Who::Missing, "a part of type web_search_call"),
        ]
    );
}

/// What search keeps of the same lines.
#[test]
fn the_words_of_a_paginated_codex_log_are_searched() {
    let said = |kind: &str, text: &str| {
        let line = serde_json::json!({"type": "event_msg", "payload": {"type": "item_completed",
            "item": {"type": kind, "content": [{"type": "text", "text": text}]}}});
        parse::line(AgentKind::Codex, line.to_string().as_bytes())
            .unwrap()
            .messages
    };
    assert!(said("UserMessage", "fix it") == [(MessageKind::Owner, "fix it".to_string())]);
    assert!(said("AgentMessage", "fixed") == [(MessageKind::Agent, "fixed".to_string())]);
    assert!(said("Reasoning", "hm").is_empty());
}
