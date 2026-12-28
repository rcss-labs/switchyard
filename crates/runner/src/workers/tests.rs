//! Made-up logs, in the shapes the CLIs write.

use super::*;
use serde_json::{json, Value};
use std::io::Write;
use std::path::PathBuf;
use std::time::{Duration, SystemTime};
use switchyard_proto::{Worker, WorkerKind};

const SESSION: &str = "11111111-2222-3333-4444-555555555555";

fn at(second: u32) -> String {
    format!("2026-01-02T03:{:02}:{:02}.000Z", second / 60, second % 60)
}

fn time(second: u32) -> DateTime<Utc> {
    at(second).parse().unwrap()
}

fn prompt(second: u32, text: &str) -> Value {
    json!({"type": "user", "timestamp": at(second), "message": {"role": "user", "content": text}})
}

fn uses(second: u32, id: &str, name: &str, input: Value) -> Value {
    json!({"type": "assistant", "timestamp": at(second), "message": {
        "role": "assistant", "model": "claude-made-up", "stop_reason": "tool_use",
        "content": [{"type": "tool_use", "id": id, "name": name, "input": input}]}})
}

fn result(second: u32, id: &str, result: Value) -> Value {
    json!({"type": "user", "timestamp": at(second), "toolUseResult": result, "message": {
        "role": "user", "content": [{"type": "tool_result", "tool_use_id": id, "content": "ok"}]}})
}

fn says(second: u32, text: &str) -> Value {
    json!({"type": "assistant", "timestamp": at(second), "message": {
        "role": "assistant", "model": "claude-made-up", "stop_reason": "end_turn",
        "content": [{"type": "text", "text": text}]}})
}

fn notification(second: u32, task: &str, status: &str) -> Value {
    json!({"type": "queue-operation", "operation": "enqueue", "timestamp": at(second),
        "content": format!("<task-notification>\n<task-id>{task}</task-id>\n<status>{status}</status>\n<summary>s</summary>\n</task-notification>")})
}

fn append(path: &Path, lines: &[Value]) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .unwrap();
    for line in lines {
        writeln!(file, "{line}").unwrap();
    }
}

struct Home {
    dir: tempfile::TempDir,
    cache: WorkerCache,
    ask: WorkersAsk,
}

impl Home {
    fn new(agent: AgentKind) -> Home {
        Home {
            dir: tempfile::tempdir().unwrap(),
            cache: WorkerCache::default(),
            ask: WorkersAsk {
                id: SESSION.into(),
                agent,
                conversations: vec!["root".into()],
                alive: true,
                since: None,
                name: "Agent".into(),
                state: WorkerState::Running,
                started_at: time(0),
                ended_at: None,
            },
        }
    }

    fn main_log(&self) -> PathBuf {
        let project = self.dir.path().join("claude/projects/p");
        project.join(format!("{SESSION}.jsonl"))
    }

    fn sub_log(&self, id: &str) -> PathBuf {
        let project = self.dir.path().join("claude/projects/p");
        project.join(format!("{SESSION}/subagents/agent-{id}.jsonl"))
    }

    fn meta(&self, id: &str, meta: Value) -> PathBuf {
        let path = self.sub_log(id).with_extension("meta.json");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, meta.to_string()).unwrap();
        path
    }

    /// A subagent that `parent` started at `second` and that uses one tool.
    fn subagent(&self, id: &str, parent: Option<&str>, second: u32) {
        let mut meta = json!({"agentType": "claude", "description": format!("job {id}"),
            "model": "haiku", "toolUseId": "t"});
        if let Some(parent) = parent {
            meta["parentAgentId"] = json!(parent);
        }
        self.meta(id, meta);
        append(
            &self.sub_log(id),
            &[
                prompt(second, "do it"),
                uses(second + 1, "u1", "Read", json!({"file_path": "/made/up"})),
            ],
        );
    }

    fn look(&self) -> Workers {
        let path = self.dir.path();
        self.cache.workers(
            &path.join("claude"),
            &path.join("codex"),
            &path.join("data"),
            &self.ask,
        )
    }

    fn detail(&self, worker: &str) -> WorkerDetail {
        let path = self.dir.path();
        self.cache.detail(
            &path.join("claude"),
            &path.join("codex"),
            &path.join("data"),
            &self.ask,
            worker,
        )
    }

    fn worker(&self, id: &str) -> Worker {
        let found = self.look();
        let worker = found.workers.iter().find(|w| w.id == id);
        worker
            .unwrap_or_else(|| panic!("no {id} in {found:?}"))
            .clone()
    }

    fn ids(&self) -> Vec<String> {
        self.look().workers.iter().map(|w| w.id.clone()).collect()
    }
}

#[test]
fn subagents_hang_under_who_started_them() {
    let home = Home::new(AgentKind::Claude);
    append(&home.main_log(), &[prompt(1, "the whole job")]);
    home.subagent("bbb", Some("aaa"), 20);
    home.subagent("aaa", None, 10);
    let found = home.look();
    assert!(found.supported);
    assert_eq!(home.ids(), ["main", "aaa", "bbb"], "ordered by start");
    let main = &found.workers[0];
    assert_eq!(
        (main.parent.as_deref(), main.kind),
        (None, WorkerKind::Main)
    );
    assert_eq!(
        (main.title.as_str(), main.state),
        ("Agent", WorkerState::Running)
    );
    let child = &found.workers[1];
    assert_eq!(child.parent.as_deref(), Some("main"));
    assert_eq!(child.kind, WorkerKind::Subagent);
    assert_eq!(
        (child.title.as_str(), child.role.as_deref()),
        ("job aaa", Some("claude"))
    );
    assert_eq!(child.model.as_deref(), Some("claude-made-up"));
    assert_eq!((child.started_at, child.ended_at), (Some(time(10)), None));
    assert_eq!(found.workers[2].parent.as_deref(), Some("aaa"));
    assert_eq!(home.detail("aaa").task.as_deref(), Some("do it"));
    assert_eq!(home.detail("main").task.as_deref(), Some("the whole job"));
    assert_eq!(home.detail("nobody"), WorkerDetail::default());
}

#[test]
fn a_finished_subagent_is_done_failed_or_stopped() {
    let home = Home::new(AgentKind::Claude);
    home.subagent("aaa", None, 10);
    home.subagent("bbb", None, 10);
    home.subagent("ccc", None, 10);
    home.subagent("ddd", None, 10);
    home.meta("aaa", json!({"description": "a", "finished": true}));
    append(&home.main_log(), &[notification(30, "bbb", "failed")]);
    home.meta("ccc", json!({"description": "c", "stoppedByUser": true}));
    append(&home.sub_log("ddd"), &[says(12, "all done")]);
    assert_eq!(home.worker("aaa").state, WorkerState::Done);
    assert_eq!(home.worker("aaa").ended_at, Some(time(11)));
    assert_eq!(home.worker("aaa").activity, None);
    assert_eq!(home.worker("bbb").state, WorkerState::Failed);
    assert_eq!(home.worker("bbb").ended_at, Some(time(30)));
    assert_eq!(home.worker("ccc").state, WorkerState::Stopped);
    assert_eq!(home.worker("ddd").state, WorkerState::Done);
}

#[test]
fn a_background_command_runs_until_its_notification() {
    let home = Home::new(AgentKind::Claude);
    let build = json!({"command": "make all\nmake check", "description": "Build it",
        "run_in_background": true});
    append(
        &home.main_log(),
        &[
            uses(1, "c1", "Bash", build),
            result(2, "c1", json!({"backgroundTaskId": "b1"})),
            // moved to the background later, without saying so beforehand
            uses(3, "c2", "Bash", json!({"command": "sleep 900"})),
            result(
                4,
                "c2",
                json!({"backgroundTaskId": "b2", "timedOutAfterMs": 1}),
            ),
            uses(5, "c3", "Bash", json!({"command": "ls"})),
            result(6, "c3", json!({"stdout": ""})),
        ],
    );
    home.subagent("aaa", None, 10);
    append(
        &home.sub_log("aaa"),
        &[
            uses(
                12,
                "c4",
                "Bash",
                json!({"command": "watch", "run_in_background": true}),
            ),
            result(13, "c4", json!({"backgroundTaskId": "b3"})),
        ],
    );
    assert_eq!(home.ids(), ["main", "b1", "b2", "aaa", "b3"]);
    let b1 = home.worker("b1");
    assert_eq!(
        (b1.kind, b1.parent.as_deref()),
        (WorkerKind::Command, Some("main"))
    );
    assert_eq!(
        (b1.title.as_str(), b1.state),
        ("Build it", WorkerState::Running)
    );
    assert_eq!((b1.started_at, b1.ended_at), (Some(time(1)), None));
    assert_eq!(home.worker("b2").title, "sleep 900");
    assert_eq!(home.worker("b3").parent.as_deref(), Some("aaa"));
    assert_eq!(
        home.detail("b1").task.as_deref(),
        Some("make all\nmake check")
    );

    // each of the ways a notification is written
    let note = notification(20, "b1", "completed")["content"].clone();
    let attached = json!({"type": "attachment", "timestamp": at(21), "attachment": {
        "type": "queued_command", "commandMode": "task-notification",
        "prompt": notification(0, "b3", "failed")["content"]}});
    append(&home.main_log(), &[prompt(20, note.as_str().unwrap())]);
    append(&home.sub_log("aaa"), &[attached]);
    assert_eq!(home.worker("b1").state, WorkerState::Done);
    assert_eq!(home.worker("b1").ended_at, Some(time(20)));
    assert_eq!(home.worker("b3").state, WorkerState::Failed);
    assert_eq!(home.worker("b2").state, WorkerState::Running);
    append(
        &home.main_log(),
        &[result(
            30,
            "x",
            json!({"task_id": "b2", "task_type": "local_bash"}),
        )],
    );
    assert_eq!(home.worker("b2").state, WorkerState::Stopped);
}

#[test]
fn the_newest_step_is_the_activity() {
    let home = Home::new(AgentKind::Claude);
    append(&home.main_log(), &[prompt(1, "go")]);
    assert_eq!(home.worker("main").activity, None);
    for i in 0..40 {
        let input = json!({"description": format!("step {i}"), "command": "true"});
        append(&home.main_log(), &[uses(2 + i, "c", "Bash", input)]);
    }
    assert_eq!(
        home.worker("main").activity.as_deref(),
        Some("Bash: step 39")
    );
    let steps = home.detail("main").steps;
    assert_eq!(steps.len(), 30);
    assert_eq!(steps[0].text, "Bash: step 10");
    assert_eq!(steps[29].at, Some(time(41)));
    append(
        &home.main_log(),
        &[says(50, &format!("\n{}\nmore", "é".repeat(300)))],
    );
    assert_eq!(home.worker("main").activity, Some("é".repeat(200)));
    append(
        &home.main_log(),
        &[uses(51, "r", "Read", json!({"file_path": "/a/b"}))],
    );
    assert_eq!(home.worker("main").activity.as_deref(), Some("Read: /a/b"));
    home.subagent("aaa", None, 60);
    home.meta("aaa", json!({"description": "d".repeat(500)}));
    append(&home.sub_log("aaa"), &[prompt(70, "more")]);
    assert_eq!(home.worker("aaa").title.chars().count(), 120);
}

#[test]
fn a_half_written_line_is_read_next_time() {
    let home = Home::new(AgentKind::Claude);
    append(&home.main_log(), &[prompt(1, "go")]);
    let line = uses(2, "c", "Bash", json!({"description": "later"})).to_string();
    let (first, rest) = line.split_at(line.len() / 2);
    let write = |text: &str| {
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .open(home.main_log())
            .unwrap();
        file.write_all(text.as_bytes()).unwrap();
    };
    write("not json at all\n");
    write(first);
    assert!(home.look().supported);
    assert_eq!(home.worker("main").activity, None);
    write(rest);
    write("\n");
    assert_eq!(home.worker("main").activity.as_deref(), Some("Bash: later"));
}

#[test]
fn an_unknown_parent_becomes_main() {
    let home = Home::new(AgentKind::Claude);
    append(&home.main_log(), &[prompt(1, "go")]);
    home.subagent("aaa", Some("gone"), 10);
    assert_eq!(home.worker("aaa").parent.as_deref(), Some("main"));
}

#[test]
fn unfinished_work_of_an_ended_agent_is_stopped() {
    let mut home = Home::new(AgentKind::Claude);
    let background = json!({"command": "x", "run_in_background": true});
    append(
        &home.main_log(),
        &[
            uses(1, "c", "Bash", background),
            result(2, "c", json!({"backgroundTaskId": "b1"})),
        ],
    );
    home.subagent("aaa", None, 10);
    home.ask.alive = false;
    home.ask.state = WorkerState::Stopped;
    let aaa = home.worker("aaa");
    assert_eq!(
        (aaa.state, aaa.ended_at),
        (WorkerState::Stopped, Some(time(11)))
    );
    assert_eq!(home.worker("b1").state, WorkerState::Stopped);
    let main = home.worker("main");
    assert_eq!((main.state, main.activity), (WorkerState::Stopped, None));
}

#[test]
fn work_from_before_this_run_is_stopped() {
    let mut home = Home::new(AgentKind::Claude);
    append(&home.main_log(), &[prompt(1, "go")]);
    home.subagent("old", None, 10);
    home.subagent("new", None, 100);
    home.ask.since = Some(time(50));
    assert_eq!(home.worker("old").state, WorkerState::Stopped);
    assert_eq!(home.worker("new").state, WorkerState::Running);
}

#[test]
fn an_interrupted_subagent_is_stopped() {
    let home = Home::new(AgentKind::Claude);
    append(&home.main_log(), &[prompt(1, "go")]);
    home.subagent("aaa", None, 10);
    append(
        &home.sub_log("aaa"),
        &[prompt(12, "[Request interrupted by user]")],
    );
    assert_eq!(home.worker("aaa").state, WorkerState::Stopped);
}

#[test]
fn the_second_look_reads_only_new_bytes() {
    let home = Home::new(AgentKind::Claude);
    append(&home.main_log(), &[prompt(1, "the first prompt")]);
    home.subagent("aaa", None, 10);
    assert_eq!(
        home.detail("main").task.as_deref(),
        Some("the first prompt")
    );
    // What was read is destroyed in place; only a reader that starts over could notice.
    for path in [home.main_log(), home.sub_log("aaa")] {
        let length = std::fs::metadata(&path).unwrap().len() as usize;
        std::fs::write(&path, format!("{}\n", "x".repeat(length - 1))).unwrap();
    }
    append(
        &home.main_log(),
        &[uses(20, "c", "Bash", json!({"description": "new"}))],
    );
    assert_eq!(home.worker("main").activity.as_deref(), Some("Bash: new"));
    assert_eq!(
        home.detail("main").task.as_deref(),
        Some("the first prompt")
    );
    assert_eq!(
        home.worker("aaa").activity.as_deref(),
        Some("Read: /made/up")
    );
    // A log that got shorter is another log: it is read from the start.
    std::fs::write(home.main_log(), format!("{}\n", prompt(30, "anew"))).unwrap();
    assert_eq!(home.detail("main").task.as_deref(), Some("anew"));
}

#[test]
fn a_resumed_subagent_runs_again() {
    let home = Home::new(AgentKind::Claude);
    home.subagent("aaa", None, 10);
    let meta = home.meta("aaa", json!({"description": "a", "finished": true}));
    let written = |second: u32| {
        let when = SystemTime::UNIX_EPOCH + Duration::from_secs(time(second).timestamp() as u64);
        std::fs::File::options()
            .write(true)
            .open(&meta)
            .unwrap()
            .set_modified(when)
            .unwrap();
    };
    written(15);
    append(&home.main_log(), &[notification(16, "aaa", "completed")]);
    assert_eq!(home.worker("aaa").state, WorkerState::Done);
    append(&home.sub_log("aaa"), &[prompt(40, "and one more thing")]);
    assert_eq!(home.worker("aaa").state, WorkerState::Running);
    assert_eq!(home.ids(), ["main", "aaa"], "still one box");
    assert_eq!(home.worker("aaa").started_at, Some(time(10)));
    written(60);
    assert_eq!(home.worker("aaa").state, WorkerState::Done);
    // told to continue, with nothing written by it yet
    append(
        &home.main_log(),
        &[result(
            80,
            "s",
            json!({"success": true, "resumedAgentId": "aaa"}),
        )],
    );
    assert_eq!(home.worker("aaa").state, WorkerState::Running);
}

#[test]
fn logs_that_are_not_understood_are_not_supported() {
    let home = Home::new(AgentKind::Claude);
    let alone = home.look();
    assert!(alone.supported, "an agent without a log yet");
    assert_eq!(alone.workers.len(), 1);
    std::fs::create_dir_all(home.main_log().parent().unwrap()).unwrap();
    std::fs::write(home.main_log(), "{\"kind\": 1}\nplain words\n").unwrap();
    assert_eq!(
        home.look(),
        Workers {
            supported: false,
            workers: Vec::new()
        }
    );
}

mod codex {
    use super::*;

    fn line(second: u32, kind: &str, payload: Value) -> Value {
        json!({"timestamp": at(second), "type": kind, "payload": payload})
    }

    fn rollout(home: &Home, second: u32, thread: &str) -> PathBuf {
        let name = format!("rollout-2026-01-02T03-00-{second:02}-{thread}.jsonl");
        home.dir.path().join("codex/sessions/2026/01/02").join(name)
    }

    fn child(home: &Home, second: u32, thread: &str, parent: &str) -> PathBuf {
        let path = rollout(home, second, thread);
        let source = json!({"subagent": {"thread_spawn": {"parent_thread_id": parent,
            "depth": 1, "agent_nickname": "Ada", "agent_role": "explorer"}}});
        append(
            &path,
            &[
                line(
                    second,
                    "session_meta",
                    json!({"id": thread, "source": source}),
                ),
                line(second, "turn_context", json!({"model": "gpt-made-up"})),
                line(
                    second,
                    "event_msg",
                    json!({"type": "task_started", "turn_id": "1"}),
                ),
                line(
                    second,
                    "inter_agent_communication",
                    json!({"content": "find the thing"}),
                ),
                line(
                    second + 1,
                    "response_item",
                    json!({"type": "function_call",
                    "name": "shell", "arguments": "{\"command\":[\"rg\",\"thing\"]}", "call_id": "c"}),
                ),
            ],
        );
        path
    }

    fn home() -> Home {
        let home = Home::new(AgentKind::Codex);
        append(
            &rollout(&home, 1, "root"),
            &[
                line(1, "session_meta", json!({"id": "root", "source": "cli"})),
                line(
                    2,
                    "response_item",
                    json!({"type": "message", "role": "user",
                    "content": [{"type": "input_text", "text": "the whole job"}]}),
                ),
            ],
        );
        home
    }

    #[test]
    fn subagents_hang_under_who_started_them() {
        let home = home();
        child(&home, 20, "grand", "kid");
        child(&home, 10, "kid", "root");
        child(&home, 30, "stranger", "another");
        assert_eq!(home.ids(), ["main", "kid", "grand"]);
        let kid = home.worker("kid");
        assert_eq!(kid.parent.as_deref(), Some("main"));
        assert_eq!(
            (kid.title.as_str(), kid.role.as_deref()),
            ("find the thing", Some("explorer"))
        );
        assert_eq!(kid.model.as_deref(), Some("gpt-made-up"));
        assert_eq!(
            (kid.state, kid.started_at),
            (WorkerState::Running, Some(time(10)))
        );
        assert_eq!(kid.activity.as_deref(), Some("shell: rg thing"));
        assert_eq!(home.worker("grand").parent.as_deref(), Some("kid"));
        assert_eq!(home.detail("main").task.as_deref(), Some("the whole job"));
        assert_eq!(home.detail("kid").task.as_deref(), Some("find the thing"));
    }

    #[test]
    fn turns_end_and_a_resumed_subagent_runs_again() {
        let mut home = home();
        let kid = child(&home, 10, "kid", "root");
        let event = |second, kind: &str| line(second, "event_msg", json!({"type": kind}));
        append(&kid, &[event(20, "task_complete")]);
        assert_eq!(home.worker("kid").state, WorkerState::Done);
        assert_eq!(home.worker("kid").ended_at, Some(time(20)));
        append(&kid, &[event(30, "task_started")]);
        assert_eq!(home.worker("kid").state, WorkerState::Running);
        append(&kid, &[event(40, "turn_aborted")]);
        assert_eq!(home.worker("kid").state, WorkerState::Stopped);
        append(
            &kid,
            &[line(
                50,
                "event_msg",
                json!({"type": "task_complete", "error": {"message": "m"}}),
            )],
        );
        assert_eq!(home.worker("kid").state, WorkerState::Failed);
        append(&kid, &[event(60, "task_started")]);
        home.ask.alive = false;
        assert_eq!(home.worker("kid").state, WorkerState::Stopped);
    }

    #[test]
    fn what_a_forked_subagent_inherited_is_not_its_own() {
        let home = home();
        let path = rollout(&home, 10, "fork");
        let source =
            json!({"subagent": {"thread_spawn": {"parent_thread_id": "root", "depth": 1}}});
        let mut old = line(
            3,
            "response_item",
            json!({"type": "message", "role": "user",
            "content": [{"type": "input_text", "text": "the parent's words"}]}),
        );
        old["ordinal"] = json!(2);
        let mut own = line(
            11,
            "inter_agent_communication",
            json!({"content": "own job"}),
        );
        own["ordinal"] = json!(5);
        append(
            &path,
            &[
                line(
                    10,
                    "session_meta",
                    json!({"id": "fork", "source": source,
                "subagent_history_start_ordinal": 5}),
                ),
                old,
                own,
            ],
        );
        assert_eq!(home.detail("fork").task.as_deref(), Some("own job"));
    }
}

#[test]
fn the_workers_of_an_earlier_conversation_stay_beside_the_new_ones() {
    let mut home = Home::new(AgentKind::Claude);
    append(&home.main_log(), &[prompt(1, "first")]);
    home.subagent("a1", None, 2);
    home.ask.conversations = vec![SESSION.into()];
    home.look();

    // `/clear`: another log, with its own subagents
    let project = home.dir.path().join("claude/projects/p");
    let subagents = project.join("cleared/subagents");
    std::fs::create_dir_all(&subagents).unwrap();
    append(
        &project.join("cleared.jsonl"),
        &[uses(20, "u9", "Read", json!({"file_path": "/made/up/new"}))],
    );
    append(&subagents.join("agent-a2.jsonl"), &[prompt(21, "more")]);
    home.ask.conversations.push("cleared".into());

    assert_eq!(home.worker("a1").kind, WorkerKind::Subagent);
    assert_eq!(home.worker("a2").kind, WorkerKind::Subagent);
    let main = home.worker("main").activity.unwrap();
    assert!(main.contains("new"), "{main}");
}

#[test]
fn the_main_box_and_its_detail_are_of_the_current_conversation() {
    let mut home = Home::new(AgentKind::Claude);
    append(&home.main_log(), &[prompt(1, "first task")]);
    let project = home.dir.path().join("claude/projects/p");
    append(&project.join("cleared.jsonl"), &[prompt(20, "new task")]);
    home.ask.conversations = vec![SESSION.into(), "cleared".into()];
    home.look();
    // Back to the first one, whose log was read first.
    home.ask.conversations = vec!["cleared".into(), SESSION.into()];
    home.look();
    assert_eq!(home.detail("main").task.as_deref(), Some("first task"));

    // A log of before that is gone takes nothing else away.
    std::fs::remove_file(project.join("cleared.jsonl")).unwrap();
    assert!(home.look().supported);
}
