use super::*;
use crate::ops::{LocalBackend, Workspace};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

struct Host {
    dir: tempfile::TempDir,
}

impl Host {
    fn new() -> Self {
        let host = Host {
            dir: tempfile::tempdir().unwrap(),
        };
        std::fs::create_dir(host.folder()).unwrap();
        host
    }

    fn folder(&self) -> PathBuf {
        self.dir.path().join("work")
    }

    fn data(&self) -> PathBuf {
        self.dir.path().join("data")
    }

    fn backend(&self) -> LocalBackend {
        let home = self.dir.path().to_path_buf();
        let programs = ProgramFinder::new(&home, None, "/usr/bin:/bin".into());
        LocalBackend::new(home)
            .with_programs(Arc::new(programs))
            .with_data_dir(self.data())
            .with_yard(self.dir.path().join("yard"))
    }

    fn put(&self, path: &str, lines: &[String]) {
        let path = self.dir.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(
            path,
            lines.iter().map(|l| format!("{l}\n")).collect::<String>(),
        )
        .unwrap();
    }

    fn claude(&self, id: &str, lines: &[String]) {
        self.put(&format!(".claude/projects/p/{id}.jsonl"), lines);
    }

    fn codex(&self, id: &str, lines: &[String]) {
        let path = format!(".codex/sessions/2026/01/02/rollout-2026-01-02T00-00-00-{id}.jsonl");
        self.put(&path, lines);
    }

    /// A stand-in for `yard`: a shell script.
    fn yard(&self, script: &str) {
        let path = self.dir.path().join("yard");
        std::fs::write(&path, format!("#!/bin/sh\n{script}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    async fn write(&self, id: &str, engines: Vec<EngineAsk>) -> HandoverWritten {
        self.try_write(id, engines).await.unwrap()
    }

    async fn try_write(&self, id: &str, engines: Vec<EngineAsk>) -> OpResult<HandoverWritten> {
        let folder = self.folder().display().to_string();
        Workspace(Arc::new(self.backend()))
            .write_handover(id, &folder, "Fix the login", engines, Vec::new(), None)
            .await
    }

    async fn page(&self, engine: EngineAsk, from: Option<u32>, count: u32) -> ConversationPage {
        Workspace(Arc::new(self.backend()))
            .conversation_page("s-1", None, engine, from, count, None)
            .await
            .unwrap()
    }
}

fn at(minute: u32) -> String {
    format!("2026-01-02T03:{minute:02}:00Z")
}

fn claude_said(who: &str, minute: u32, text: &str) -> String {
    serde_json::json!({"type": who, "timestamp": at(minute), "message": {"content": text}})
        .to_string()
}

fn codex_said(kind: &str, minute: u32, text: &str) -> String {
    serde_json::json!({"type": "event_msg", "timestamp": at(minute),
        "payload": {"type": kind, "message": text}})
    .to_string()
}

fn codex_output(minute: u32, text: &str) -> String {
    serde_json::json!({"type": "response_item", "timestamp": at(minute),
        "payload": {"type": "function_call_output", "output": text}})
    .to_string()
}

fn ask(agent: AgentKind, conversations: &[&str]) -> EngineAsk {
    EngineAsk {
        agent,
        conversations: conversations.iter().map(|c| c.to_string()).collect(),
        since: None,
    }
}

fn read(written: &HandoverWritten) -> String {
    std::fs::read_to_string(&written.path).unwrap()
}

fn texts(entries: &[Numbered]) -> Vec<(u32, &str)> {
    entries.iter().map(|e| (e.n, e.text.as_str())).collect()
}

#[tokio::test]
async fn two_engines_become_one_file_in_order() {
    let host = Host::new();
    host.claude(
        "c-1",
        &[
            claude_said("user", 1, "the task"),
            claude_said("assistant", 2, "claude begins"),
            claude_said("user", 7, "go on"),
        ],
    );
    host.codex("x-1", &[codex_said("agent_message", 4, "codex works")]);
    let mut claude = ask(AgentKind::Claude, &["c-1"]);
    claude.since = Some(at(2).parse().unwrap());

    let written = host
        .write("s-1", vec![claude, ask(AgentKind::Codex, &["x-1"])])
        .await;

    assert_eq!(written.count, 4);
    assert!(written.gaps.is_empty(), "{:?}", written.gaps);
    assert_eq!(written.since_first, Some(3));
    let first = written.first.as_ref().unwrap();
    assert_eq!((first.n, first.text.as_str()), (1, "the task"));
    assert_eq!(
        texts(&written.latest),
        [
            (1, "the task"),
            (2, "claude begins"),
            (3, "codex works"),
            (4, "go on")
        ]
    );
    assert_eq!(written.latest[2].agent, AgentKind::Codex);
    assert_eq!(
        written.path,
        host.folder()
            .join(".switchyard/handover-s-1.md")
            .display()
            .to_string()
    );
    let file = read(&written);
    assert!(file.starts_with(
        "# History of Fix the login\nClaude Code: 2026-01-02 03:01 UTC to 2026-01-02 03:07 UTC\nCodex: "
    ));
    let headings: Vec<&str> = file.lines().filter(|l| l.starts_with("##")).collect();
    assert_eq!(
        headings,
        [
            "## Claude Code",
            "### [1] User, 2026-01-02 03:01:00",
            "### [2] Claude Code, 2026-01-02 03:02:00",
            "## Codex",
            "### [3] Codex, 2026-01-02 03:04:00",
            "## Claude Code",
            "### [4] User, 2026-01-02 03:07:00",
        ]
    );
}

#[tokio::test]
async fn a_conversation_that_is_gone_is_a_gap_and_the_rest_is_written() {
    let host = Host::new();
    host.claude("c-1", &[claude_said("user", 1, "the task")]);
    let picture = serde_json::json!({"type": "user", "timestamp": at(2),
        "message": {"content": [{"type": "image"}]}})
    .to_string();
    host.codex(
        "x-1",
        &[
            "not json".into(),
            codex_said("agent_message", 3, "codex works"),
            "{".into(),
        ],
    );
    host.claude("c-2", &[picture]);

    let written = host
        .write(
            "s-1",
            vec![
                ask(AgentKind::Claude, &["c-1", "c-2", "../p/c-1"]),
                ask(AgentKind::Codex, &["gone", "x-1"]),
            ],
        )
        .await;

    assert_eq!(
        written.gaps,
        [
            "The conversation of Claude Code could not be found.",
            "The conversation of Codex could not be found.",
            "2 lines of the conversation of Codex could not be understood.",
        ]
    );
    let file = read(&written);
    assert!(file.contains("a picture"), "{file}");
    assert!(file.contains("codex works"), "{file}");
    assert_eq!(written.count, 5);
}

#[tokio::test]
async fn a_codex_conversation_in_the_home_of_the_session_is_read() {
    let host = Host::new();
    host.put(
        "data/sessions/s-1/.switchyard/sessions/2026/rollout-2026-x-1.jsonl",
        &[codex_said("agent_message", 1, "from the old home")],
    );
    let written = host
        .write("s-1", vec![ask(AgentKind::Codex, &["x-1"])])
        .await;
    assert_eq!(texts(&written.latest), [(1, "from the old home")]);
}

#[tokio::test]
async fn the_newest_entries_are_cut_and_the_first_message_is_the_owners() {
    let host = Host::new();
    let long = "a".repeat(20_000);
    let output = format!(
        "{}{}{}",
        "h".repeat(1024),
        "m".repeat(5000),
        "t".repeat(1024)
    );
    let mut lines = vec![codex_said("user_message", 1, &long)];
    lines.extend((0..20).map(|_| codex_said("agent_message", 2, &long)));
    lines.push(codex_output(3, &output));
    host.codex("x-1", &lines);

    let written = host
        .write("s-1", vec![ask(AgentKind::Codex, &["x-1"])])
        .await;

    let first = written.first.as_ref().unwrap();
    assert!(first.cut && first.text.len() <= 8 * 1024);
    let total: usize = written.latest.iter().map(|e| e.text.len()).sum();
    assert!(total <= 64 * 1024, "{total}");
    assert_eq!(written.latest.last().unwrap().n, written.count);
    assert!(written.latest.len() >= 7);
    assert!(written
        .latest
        .iter()
        .all(|e| e.cut && e.text.len() <= 8 * 1024));
    let last = &written.latest.last().unwrap().text;
    assert!(last.starts_with(&"h".repeat(1024)) && last.ends_with(&"t".repeat(1024)));
    assert!(!last.contains('m'), "{last}");
    assert!(read(&written).contains(&output), "the file has it whole");
}

#[tokio::test]
async fn two_agents_in_one_folder_have_a_file_each() {
    let host = Host::new();
    host.claude("c-1", &[claude_said("user", 1, "first agent")]);
    host.claude("c-2", &[claude_said("user", 1, "second agent")]);
    let first = host
        .write("s-1", vec![ask(AgentKind::Claude, &["c-1"])])
        .await;
    let second = host
        .write("s-2", vec![ask(AgentKind::Claude, &["c-2"])])
        .await;
    assert_ne!(first.path, second.path);
    assert!(read(&first).contains("first agent"));
    assert!(read(&second).contains("second agent"));
}

#[tokio::test]
async fn ten_megabytes_take_less_than_ten_seconds_and_the_answer_stays_small() {
    let host = Host::new();
    let text = "word ".repeat(200);
    let lines: Vec<String> = (0..10_000)
        .map(|i| claude_said(["user", "assistant"][i % 2], 1, &text))
        .collect();
    assert!(lines.iter().map(String::len).sum::<usize>() > 10 << 20);
    host.claude("c-1", &lines);

    let started = Instant::now();
    let written = host
        .write("s-1", vec![ask(AgentKind::Claude, &["c-1"])])
        .await;

    assert!(started.elapsed() < Duration::from_secs(10));
    assert_eq!(written.count, 10_000);
    let answer = serde_json::to_string(&written).unwrap();
    assert!(answer.len() < 80 * 1024, "{}", answer.len());
}

#[tokio::test]
async fn the_page_has_from_and_count() {
    let host = Host::new();
    let lines: Vec<String> = (0..10)
        .map(|i| claude_said("user", i, &format!("message {i}")))
        .collect();
    host.claude("c-1", &lines[..4]);
    host.claude("c-2", &lines[4..]);
    let engine = ask(AgentKind::Claude, &["c-1", "c-2"]);
    let said = |page: &ConversationPage| -> Vec<String> {
        page.entries.iter().map(|e| e.text.clone()).collect()
    };

    let page = host.page(engine.clone(), Some(3), 2).await;
    assert_eq!((page.from, page.total), (3, 10));
    assert_eq!(said(&page), ["message 3", "message 4"]);
    let page = host.page(engine.clone(), None, 3).await;
    assert_eq!((page.from, page.total), (7, 10));
    assert_eq!(said(&page), ["message 7", "message 8", "message 9"]);
    let page = host.page(engine, Some(50), 3).await;
    assert_eq!((page.from, page.entries.len()), (10, 0));
}

// A line of the link holds 1 MB at most.
#[tokio::test]
async fn a_page_of_long_texts_fits_the_link() {
    let host = Host::new();
    let lines: Vec<String> = (0..40)
        .map(|i| claude_said("user", i, &format!("{i} {}", "x".repeat(100_000))))
        .collect();
    host.claude("c-1", &lines);
    let engine = ask(AgentKind::Claude, &["c-1"]);

    let newest = host.page(engine.clone(), None, 40).await;
    assert!(serde_json::to_string(&newest).unwrap().len() < 900 * 1024);
    assert_eq!(newest.from as usize + newest.entries.len(), 40);
    assert!(newest
        .entries
        .iter()
        .all(|e| e.cut && e.text.len() <= 64 * 1024));
    // The apps page backwards: what does not fit is left out at the start, and `from` says so.
    let earlier = host.page(engine, Some(2), 20).await;
    assert!(earlier.from > 2, "{}", earlier.from);
    assert_eq!(earlier.from as usize + earlier.entries.len(), 22);
    let first = format!("{} ", earlier.from);
    assert!(earlier.entries[0].text.starts_with(&first));
    assert!(serde_json::to_string(&earlier).unwrap().len() < 900 * 1024);
}

#[tokio::test]
async fn a_session_id_that_is_a_path_is_refused() {
    let host = Host::new();
    for id in ["../s-1", "a/b", ""] {
        let engines = vec![ask(AgentKind::Claude, &["c-1"])];
        assert!(host.try_write(id, engines.clone()).await.is_err(), "{id}");
        let page = Workspace(Arc::new(host.backend()))
            .conversation_page(id, None, engines[0].clone(), None, 5, None)
            .await;
        assert!(page.is_err(), "{id}");
    }
    assert!(!host.folder().join(".switchyard").exists());
}

#[tokio::test]
async fn the_file_is_for_the_owner_alone() {
    let host = Host::new();
    let written = host.write("s-1", Vec::new()).await;
    let mode = std::fs::metadata(&written.path)
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);
    let mut left: Vec<_> = std::fs::read_dir(host.folder().join(".switchyard"))
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    left.sort();
    assert_eq!(left, [".gitignore", "handover-s-1.md"]);
}

#[tokio::test]
async fn a_link_in_the_place_of_the_file_is_not_followed() {
    let host = Host::new();
    let victim = host.dir.path().join("victim");
    std::fs::write(&victim, "kept").unwrap();
    let state = host.folder().join(".switchyard");
    std::fs::create_dir(&state).unwrap();
    std::os::unix::fs::symlink(&victim, state.join("handover-s-1.md")).unwrap();

    let written = host.write("s-1", Vec::new()).await;

    assert_eq!(std::fs::read_to_string(&victim).unwrap(), "kept");
    assert!(std::fs::symlink_metadata(&written.path).unwrap().is_file());

    std::fs::remove_dir_all(&state).unwrap();
    let elsewhere = host.dir.path().join("elsewhere");
    std::fs::create_dir(&elsewhere).unwrap();
    std::os::unix::fs::symlink(&elsewhere, &state).unwrap();
    assert!(host.try_write("s-1", Vec::new()).await.is_err());
    assert_eq!(std::fs::read_dir(&elsewhere).unwrap().count(), 0);
}

#[tokio::test]
async fn in_an_existing_repository_the_file_is_not_shown_by_git_status() {
    let host = Host::new();
    let repo = host.folder();
    let git = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .args(args)
            .current_dir(&repo)
            .env_remove("GIT_DIR")
            .output()
            .unwrap();
        assert!(out.status.success());
        String::from_utf8(out.stdout).unwrap()
    };
    git(&["init", "--quiet"]);
    let below = repo.join("below");
    std::fs::create_dir(&below).unwrap();
    for folder in [&repo, &below] {
        Workspace(Arc::new(host.backend()))
            .write_handover(
                "s-1",
                &folder.display().to_string(),
                "t",
                Vec::new(),
                Vec::new(),
                None,
            )
            .await
            .unwrap();
    }
    assert_eq!(git(&["status", "--porcelain", "--untracked-files=all"]), "");
}

fn line(who: &str, text: &str) -> String {
    serde_json::json!({"at": at(1), "who": who, "text": text}).to_string()
}

#[tokio::test]
async fn opencode_is_read_through_yard_and_what_was_read_is_kept() {
    let host = Host::new();
    let good = line("owner", "asked of opencode");
    let part = line("agent", "the part that came");
    host.yard(&format!(
        "test \"$1 $2 $3 $4\" = 'conversation --opencode opencode --id' || exit 9\n\
         case $5 in\n\
         ses_good) printf '%s\\n' '{good}';;\n\
         ses_half) printf '%s\\n' '{part}'; echo 'a sentence of yard' >&2; exit 3;;\n\
         ses_none) exit 4;;\n\
         esac"
    ));

    let written = host
        .write(
            "s-1",
            vec![ask(
                AgentKind::Opencode,
                &["ses_good", "ses_half", "ses_none"],
            )],
        )
        .await;

    assert_eq!(
        written.gaps,
        [
            "The conversation of OpenCode could not be read.",
            "The conversation of OpenCode could not be found.",
        ]
    );
    assert_eq!(
        texts(&written.latest),
        [(1, "asked of opencode"), (2, "the part that came")]
    );
}

#[tokio::test]
async fn an_opencode_reading_that_does_not_end_is_stopped_with_its_group() {
    let host = Host::new();
    let part = line("agent", "before it hung");
    let mark = host.dir.path().join("child");
    host.yard(&format!(
        "printf '%s\\n' '{part}'\nsleep 30 &\necho $! > '{}'\nwait",
        mark.display()
    ));
    let backend = host.backend().with_opencode_limit(Duration::from_secs(1));
    let folder = host.folder().display().to_string();

    let started = Instant::now();
    let written = Workspace(Arc::new(backend))
        .write_handover(
            "s-1",
            &folder,
            "t",
            vec![ask(AgentKind::Opencode, &["ses_1"])],
            Vec::new(),
            None,
        )
        .await
        .unwrap();

    assert!(started.elapsed() < Duration::from_secs(10));
    assert_eq!(
        written.gaps,
        ["The conversation of OpenCode could not be read."]
    );
    assert_eq!(texts(&written.latest), [(1, "before it hung")]);
    let child: i32 = std::fs::read_to_string(&mark)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    std::thread::sleep(Duration::from_millis(200));
    // SAFETY: signal 0 only asks whether the process is there.
    assert_ne!(unsafe { libc::kill(child, 0) }, 0);
}

fn handed_over() -> String {
    format!(
        "{TAKES_OVER}Claude Code in this folder.\n\nThe whole history is in /w/.switchyard/handover-s-1.md."
    )
}

const HANDED_OVER_LINE: &str = "a message of Switchyard that handed the work over";

#[tokio::test]
async fn a_handover_message_is_not_the_owners() {
    let host = Host::new();
    host.codex(
        "x-1",
        &[
            codex_said("user_message", 1, &handed_over()),
            codex_said("user_message", 2, "and the tests"),
        ],
    );
    // A new OpenCode conversation has Switchyard's instructions ahead of its first message.
    let told = line("owner", &format!("How to use yard.\n\n{}", handed_over()));
    host.yard(&format!("printf '%s\\n' '{}'", told.replace('\'', "'\\''")));
    let engines = vec![
        ask(AgentKind::Codex, &["x-1"]),
        ask(AgentKind::Opencode, &["ses_1"]),
    ];

    let written = host.write("s-1", engines.clone()).await;

    assert!(written.gaps.is_empty(), "{:?}", written.gaps);
    assert_eq!(written.first.as_ref().unwrap().text, "and the tests");
    assert_eq!(
        texts(&written.latest),
        [
            (1, HANDED_OVER_LINE),
            (2, HANDED_OVER_LINE),
            (3, "and the tests")
        ]
    );
    assert!(written.latest[..2].iter().all(|e| e.who == Who::Missing));
    let file = read(&written);
    assert!(!file.contains(TAKES_OVER), "{file}");
    assert!(file.contains(HANDED_OVER_LINE), "{file}");
    let page = host.page(engines[0].clone(), None, 5).await;
    assert!(page.entries[0].who == Who::Missing);
    assert_eq!(page.entries[0].text, HANDED_OVER_LINE);
}

#[tokio::test]
async fn an_owners_text_with_the_same_first_words_stays() {
    let host = Host::new();
    let own = format!("{TAKES_OVER}Dana: finish the login page.");
    let quoted = format!("Why did it say this?\n\n{}", handed_over());
    host.codex(
        "x-1",
        &[
            codex_said("user_message", 1, &own),
            codex_said("user_message", 2, &quoted),
        ],
    );
    let written = host
        .write("s-1", vec![ask(AgentKind::Codex, &["x-1"])])
        .await;
    assert_eq!(
        texts(&written.latest),
        [(1, own.as_str()), (2, quoted.as_str())]
    );
    assert!(written.latest.iter().all(|e| e.who == Who::Owner));
}

#[tokio::test]
async fn the_file_has_a_mark_where_the_engine_was_paused() {
    let host = Host::new();
    host.claude("c-1", &[claude_said("user", 1, "the task")]);
    host.codex("x-1", &[codex_said("agent_message", 4, "codex works")]);
    let paused_at = |minute| {
        let mut claude = ask(AgentKind::Claude, &["c-1"]);
        claude.since = Some(at(minute).parse().unwrap());
        vec![claude, ask(AgentKind::Codex, &["x-1"])]
    };

    let file = read(&host.write("s-1", paused_at(2)).await);
    assert!(
        file.contains("~~~~\n\n> Claude Code was paused here.\n\n\n## Codex\n\n### [2] Codex"),
        "{file}"
    );
    let file = read(&host.write("s-1", paused_at(5)).await);
    assert!(!file.contains("paused here"), "{file}");
}

/// The answer as the link carries it.
fn size(written: &HandoverWritten) -> usize {
    serde_json::to_string(written).unwrap().len()
}

#[tokio::test]
async fn thousands_of_short_entries_keep_the_answer_small() {
    let host = Host::new();
    let lines: Vec<String> = (0..5000).map(|_| claude_said("user", 1, "a")).collect();
    host.claude("c-1", &lines);
    let written = host
        .write("s-1", vec![ask(AgentKind::Claude, &["c-1"])])
        .await;
    assert!(size(&written) < 80 * 1024, "{}", size(&written));
    assert_eq!(written.latest.last().unwrap().n, 5000);
}

#[tokio::test]
async fn text_that_needs_escaping_keeps_the_answer_small() {
    let host = Host::new();
    let text = "\u{1}".repeat(20_000);
    let lines: Vec<String> = (0..20).map(|_| claude_said("user", 1, &text)).collect();
    host.claude("c-1", &lines);
    let written = host
        .write("s-1", vec![ask(AgentKind::Claude, &["c-1"])])
        .await;
    assert!(size(&written) < 80 * 1024, "{}", size(&written));
    assert!(written.first.as_ref().unwrap().cut);
    assert!(written.latest.len() >= 7, "{}", written.latest.len());
}

#[tokio::test]
async fn a_state_folder_that_becomes_a_link_while_reading_is_refused() {
    let host = Host::new();
    let elsewhere = host.dir.path().join("elsewhere");
    std::fs::create_dir(&elsewhere).unwrap();
    // It runs after the folder was looked at, while the conversations are read.
    host.yard(&format!(
        "rm -rf .switchyard\nln -s '{}' .switchyard",
        elsewhere.display()
    ));
    let written = host
        .try_write("s-1", vec![ask(AgentKind::Opencode, &["ses_1"])])
        .await;
    assert!(written.is_err());
    assert_eq!(std::fs::read_dir(&elsewhere).unwrap().count(), 0);
}

#[tokio::test]
async fn an_engine_without_a_time_takes_the_place_of_its_ask() {
    let host = Host::new();
    host.claude("c-1", &[claude_said("user", 1, "the task")]);
    host.codex("x-1", &[codex_said("agent_message", 4, "codex works")]);
    let timeless = serde_json::json!({"who": "agent", "text": "no time"}).to_string();
    host.yard(&format!("printf '%s\\n' '{timeless}'"));
    let written = host
        .write(
            "s-1",
            vec![
                ask(AgentKind::Claude, &["c-1"]),
                ask(AgentKind::Opencode, &["ses_1"]),
                ask(AgentKind::Codex, &["x-1"]),
            ],
        )
        .await;
    assert_eq!(
        texts(&written.latest),
        [(1, "the task"), (2, "no time"), (3, "codex works")]
    );
}

#[tokio::test]
async fn a_line_over_the_limit_is_counted_as_not_understood() {
    let host = Host::new();
    let long = "x".repeat(switchyard_conversation::LINE_BYTES + 1);
    host.claude("c-1", &[long, "not json".into()]);
    let written = host
        .write("s-1", vec![ask(AgentKind::Claude, &["c-1"])])
        .await;
    assert_eq!(
        written.gaps,
        ["2 lines of the conversation of Claude Code could not be understood."]
    );
}

/// The handover reads a stopped engine; a page may read a log while a line is being written.
#[tokio::test]
async fn a_cut_last_line_is_a_gap_of_the_handover_and_not_of_a_page() {
    let host = Host::new();
    let whole = claude_said("user", 1, "the task");
    host.put(".claude/projects/p/c-1.jsonl", std::slice::from_ref(&whole));
    let path = host.dir.path().join(".claude/projects/p/c-1.jsonl");
    let mut file = std::fs::OpenOptions::new().append(true).open(path).unwrap();
    std::io::Write::write_all(&mut file, br#"{"type":"assist"#).unwrap();

    let engine = ask(AgentKind::Claude, &["c-1"]);
    let written = host.write("s-1", vec![engine.clone()]).await;
    assert_eq!(
        written.gaps,
        ["1 line of the conversation of Claude Code could not be understood."]
    );
    let page = host.page(engine, None, 10).await;
    assert!(page.gaps.is_empty(), "{:?}", page.gaps);
    assert_eq!(page.total, 1);
}

#[tokio::test]
async fn a_codex_item_of_an_unknown_kind_is_no_gap() {
    let host = Host::new();
    let search = r#"{"type":"response_item","payload":{"type":"web_search_call"}}"#;
    host.codex("x-1", &[search.into()]);
    let written = host
        .write("s-1", vec![ask(AgentKind::Codex, &["x-1"])])
        .await;
    assert!(written.gaps.is_empty(), "{:?}", written.gaps);
    assert!(read(&written).contains("a part of type web_search_call"));
}

#[tokio::test]
async fn a_rollout_that_cannot_be_read_does_not_stop_the_later_ones() {
    let host = Host::new();
    let name = |day| format!(".codex/sessions/rollout-2026-01-0{day}-x-1.jsonl");
    host.put(&name(1), &[codex_said("agent_message", 1, "closed")]);
    host.put(&name(2), &[codex_said("agent_message", 2, "open")]);
    let closed = host.dir.path().join(name(1));
    std::fs::set_permissions(&closed, std::fs::Permissions::from_mode(0o000)).unwrap();

    let written = host
        .write("s-1", vec![ask(AgentKind::Codex, &["x-1"])])
        .await;

    assert_eq!(
        written.gaps,
        ["The conversation of Codex could not be read."]
    );
    assert_eq!(texts(&written.latest), [(1, "open")]);
}

#[tokio::test]
async fn when_git_fails_the_file_is_written_and_the_owner_is_told() {
    let host = Host::new();
    std::fs::write(host.folder().join(".git"), "nonsense").unwrap();
    let written = host.write("s-1", Vec::new()).await;
    assert_eq!(written.gaps, [MAY_SHOW_IN_GIT]);
    assert!(std::path::Path::new(&written.path).is_file());
}

#[tokio::test]
async fn the_state_folder_hides_itself_unless_it_is_tracked() {
    let host = Host::new();
    let hide = host.folder().join(".switchyard/.gitignore");
    host.write("s-1", Vec::new()).await;
    assert_eq!(std::fs::read_to_string(&hide).unwrap(), "*\n");

    std::fs::write(&hide, "mine\n").unwrap();
    host.write("s-1", Vec::new()).await;
    assert_eq!(std::fs::read_to_string(&hide).unwrap(), "mine\n");

    std::fs::remove_file(&hide).unwrap();
    std::fs::write(host.folder().join(".switchyard/notes"), "tracked").unwrap();
    for args in [
        &["init", "--quiet"][..],
        &["add", "-f", ".switchyard/notes"],
    ] {
        let status = std::process::Command::new("git")
            .args(args)
            .current_dir(host.folder())
            .env_remove("GIT_DIR")
            .status()
            .unwrap();
        assert!(status.success());
    }
    host.write("s-1", Vec::new()).await;
    assert!(!hide.exists());
}

#[tokio::test]
async fn a_folder_in_the_place_of_the_file_is_named() {
    let host = Host::new();
    let path = host.folder().join(".switchyard/handover-s-1.md");
    std::fs::create_dir_all(&path).unwrap();
    let error = host.try_write("s-1", Vec::new()).await.err().unwrap();
    assert_eq!(
        error.0,
        format!("{} is a folder, not a file: remove it.", path.display())
    );
    assert_eq!(
        std::fs::read_dir(path.parent().unwrap()).unwrap().count(),
        2
    );
}

#[tokio::test]
async fn what_was_read_is_written_when_the_time_is_over() {
    let host = Host::new();
    let part = line("agent", "before it hung");
    host.yard(&format!(
        "echo \"$5\" >> '{}'\nprintf '%s\\n' '{part}'\nexec sleep 30",
        host.dir.path().join("asked").display()
    ));
    let backend = host.backend().with_handover_limit(Duration::from_secs(1));
    let folder = host.folder().display().to_string();
    host.claude("c-1", &[claude_said("user", 1, "not reached")]);

    let started = Instant::now();
    let engines = vec![
        ask(AgentKind::Opencode, &["ses_1", "ses_2"]),
        ask(AgentKind::Claude, &["c-1"]),
    ];
    let written = Workspace(Arc::new(backend))
        .write_handover("s-1", &folder, "t", engines, Vec::new(), None)
        .await
        .unwrap();

    assert!(started.elapsed() < Duration::from_secs(10));
    assert_eq!(
        written.gaps,
        [
            "The conversation of OpenCode could not be read.",
            "The conversation of Claude Code could not be read.",
        ]
    );
    assert_eq!(texts(&written.latest), [(1, "before it hung")]);
    let asked = std::fs::read_to_string(host.dir.path().join("asked")).unwrap();
    assert_eq!(asked, "ses_1\n", "none is started after the time");
}

#[tokio::test]
async fn one_history_of_an_agent_is_written_at_a_time() {
    let host = Arc::new(Host::new());
    let started = host.dir.path().join("started");
    let go = host.dir.path().join("go");
    host.yard(&format!(
        ": > '{}'\nwhile [ ! -e '{}' ]; do sleep 0.05; done",
        started.display(),
        go.display()
    ));
    let engines = vec![ask(AgentKind::Opencode, &["ses_1"])];
    let first = tokio::spawn({
        let (host, engines) = (host.clone(), engines.clone());
        async move { host.try_write("s-1", engines).await.map(drop) }
    });
    while !started.exists() {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    assert!(host.try_write("s-1", Vec::new()).await.is_err());
    assert!(host.try_write("s-2", Vec::new()).await.is_ok());
    std::fs::write(go, "").unwrap();
    first.await.unwrap().unwrap();
    assert!(host.try_write("s-1", Vec::new()).await.is_ok());
}

#[tokio::test]
async fn a_page_of_opencode_is_read_in_the_agents_folder() {
    let host = Host::new();
    host.yard("printf '{\"who\":\"agent\",\"text\":\"%s\"}\\n' \"$(basename \"$PWD\")\"");
    let folder = host.folder().display().to_string();
    let engine = ask(AgentKind::Opencode, &["ses_1"]);
    let page = Workspace(Arc::new(host.backend()))
        .conversation_page("s-1", Some(&folder), engine, None, 5, None)
        .await
        .unwrap();
    assert_eq!(page.entries[0].text, "work");
}

// OpenCode's server has a group of its own: only `yard` can end it, when it is asked first.
#[tokio::test]
async fn a_server_in_a_group_of_its_own_is_ended_too() {
    let host = Host::new();
    let mark = host.dir.path().join("server");
    host.yard(&format!(
        "perl -e 'setpgrp(0,0); exec \"sleep\", \"30\"' >/dev/null &\n\
         server=$!\necho $server > '{}'\ntrap 'kill $server; exit 143' TERM\nwait",
        mark.display()
    ));
    let backend = host.backend().with_opencode_limit(Duration::from_secs(1));
    let folder = host.folder().display().to_string();
    let engines = vec![ask(AgentKind::Opencode, &["ses_1"])];
    Workspace(Arc::new(backend))
        .write_handover("s-1", &folder, "t", engines, Vec::new(), None)
        .await
        .unwrap();
    let server: i32 = std::fs::read_to_string(&mark)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    std::thread::sleep(Duration::from_millis(200));
    // SAFETY: signal 0 only asks whether the process is there.
    assert_ne!(unsafe { libc::kill(server, 0) }, 0);
}

#[tokio::test]
async fn asides_are_written_whole_and_added_to_a_history_that_is_there() {
    let host = Host::new();
    let folder = host.folder().display().to_string();
    let workspace = Workspace(Arc::new(host.backend()));
    let aside = |text: &str| Aside {
        label: "A remark of the owner".into(),
        text: text.into(),
    };
    let long = "r ".repeat(20 * 1024);
    let written = workspace
        .write_handover("s-1", &folder, "t", Vec::new(), vec![aside(&long)], None)
        .await
        .unwrap();

    workspace
        .keep_asides("s-1", &folder, vec![aside("said later")])
        .await
        .unwrap();

    let history = std::fs::read_to_string(&written.path).unwrap();
    assert!(history.contains(&long));
    assert!(history.contains("said later"));
    assert_eq!(written.count, 0);
}

/// A Codex `/fork` of `parent`, as its log begins.
fn codex_fork(host: &Host, parent: &str, id: &str, said: &str) {
    let path = format!(".codex/sessions/2026/01/02/rollout-2026-01-02T00-00-00-{parent}.jsonl");
    let length = std::fs::metadata(host.dir.path().join(path)).map_or(0, |m| m.len());
    let meta = serde_json::json!({"type": "session_meta", "payload": {"id": id,
        "history_base": {"thread_id": parent, "end_byte_offset": length}}});
    host.codex(id, &[meta.to_string(), codex_said("user_message", 5, said)]);
}

#[tokio::test]
async fn a_codex_fork_is_read_with_what_came_before_it_once() {
    let host = Host::new();
    let parent = codex_said("user_message", 1, "the task");
    host.codex("x-1", std::slice::from_ref(&parent));
    codex_fork(&host, "x-1", "x-2", "in the fork");
    host.codex(
        "x-1",
        &[parent, codex_said("user_message", 9, "the parent goes on")],
    );

    let page = host.page(ask(AgentKind::Codex, &["x-2"]), None, 10).await;
    let said: Vec<&str> = page.entries.iter().map(|e| e.text.as_str()).collect();
    assert_eq!(said, ["the task", "in the fork"]);
    assert!(page.gaps.is_empty(), "{:?}", page.gaps);

    let written = host
        .write("s-1", vec![ask(AgentKind::Codex, &["x-1", "x-2"])])
        .await;
    assert_eq!(
        texts(&written.latest),
        [
            (1, "the task"),
            (2, "the parent goes on"),
            (3, "in the fork")
        ]
    );
    assert!(written.gaps.is_empty(), "{:?}", written.gaps);
}

#[tokio::test]
async fn a_fork_whose_parent_is_gone_names_the_gap() {
    let host = Host::new();
    codex_fork(&host, "x-1", "x-2", "in the fork");

    let page = host.page(ask(AgentKind::Codex, &["x-2"]), None, 10).await;
    assert_eq!(page.total, 1);
    assert_eq!(
        page.gaps,
        ["What came before a /fork in the conversation of Codex could not be found."]
    );
}
