//! The index over invented conversation files.

use serde_json::{json, Value};
use std::io::Write;
use std::path::{Path, PathBuf};
use switchyard_proto::{AgentKind, MessageKind, SearchConversation, SearchQuery};
use switchyard_search::{Index, Roots};

struct Home {
    dir: tempfile::TempDir,
    index: Index,
}

impl Home {
    fn new() -> Home {
        let dir = tempfile::tempdir().unwrap();
        let index = Index::open(&dir.path().join("search.db")).unwrap();
        Home { dir, index }
    }

    fn roots(&self) -> Roots {
        Roots {
            claude: vec![self.dir.path().join("claude/projects")],
            codex: vec![self.dir.path().join("codex/sessions")],
        }
    }

    fn claude(&self, id: &str) -> PathBuf {
        let dir = self.dir.path().join("claude/projects/-work-shop");
        std::fs::create_dir_all(&dir).unwrap();
        dir.join(format!("{id}.jsonl"))
    }

    fn update(&self) {
        self.index.update(&self.roots(), &mut |_| true).unwrap();
    }

    fn keys(&self, words: &str) -> Vec<String> {
        self.ask(SearchQuery {
            words: words.into(),
            ..SearchQuery::default()
        })
    }

    fn ask(&self, query: SearchQuery) -> Vec<String> {
        let found = self.index.search(&query).unwrap();
        found.hits.into_iter().map(|h| h.key).collect()
    }
}

fn append(path: &Path, lines: &[Value]) {
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .unwrap();
    for line in lines {
        writeln!(file, "{line}").unwrap();
    }
}

fn owner(text: &str, at: &str) -> Value {
    json!({"type": "user", "cwd": "/work/shop", "timestamp": at,
           "message": {"role": "user", "content": text}})
}

fn agent(text: &str, at: &str) -> Value {
    json!({"type": "assistant", "cwd": "/work/shop", "timestamp": at,
           "message": {"role": "assistant", "content": [
               {"type": "thinking", "thinking": "secretthought"},
               {"type": "text", "text": text},
               {"type": "tool_use", "name": "Bash", "input": {"command": "make invoices"}}]}})
}

fn result(text: &str) -> Value {
    json!({"type": "user", "timestamp": "2026-12-01T10:00:02Z", "message": {"role": "user",
           "content": [{"type": "tool_result", "content": text}]}})
}

const A: &str = "aaaaaaaa-0000-0000-0000-000000000001";
const B: &str = "bbbbbbbb-0000-0000-0000-000000000002";

fn two() -> Home {
    let home = Home::new();
    append(
        &home.claude(A),
        &[
            owner(
                "Please fix the invoice export\n<system-reminder>injectedword</system-reminder>",
                "2026-12-01T10:00:00Z",
            ),
            agent(
                "The export now handles empty rows.\nDone and tested.",
                "2026-12-01T10:00:01Z",
            ),
            result("error: stacktraceword at line 3"),
            json!({"type": "ai-title", "aiTitle": "Invoice export fix", "sessionId": A}),
        ],
    );
    let codex = home.dir.path().join("codex/sessions/2026/12/02");
    std::fs::create_dir_all(&codex).unwrap();
    append(
        &codex.join(format!("rollout-2026-12-02-{B}.jsonl")),
        &[
            json!({"type": "session_meta", "timestamp": "2026-12-02T09:00:00Z",
                   "payload": {"id": B, "cwd": "/work/billing"}}),
            json!({"type": "event_msg", "timestamp": "2026-12-02T09:00:01Z",
                   "payload": {"type": "user_message", "message": "why is the export slow"}}),
            json!({"type": "event_msg", "timestamp": "2026-12-02T09:00:02Z",
                   "payload": {"type": "agent_message", "message": "Every invoice was read twice."}}),
        ],
    );
    home.update();
    home
}

#[test]
fn search_reads_the_kinds_that_can_be_searched() {
    let home = two();
    let found = home
        .index
        .search(&SearchQuery {
            words: "export".into(),
            ..SearchQuery::default()
        })
        .unwrap();
    let agents: Vec<AgentKind> = found.hits.iter().map(|h| h.agent).collect();
    assert!(agents.contains(&AgentKind::Claude));
    assert!(agents.contains(&AgentKind::Codex));
}

#[test]
fn all_words_must_occur_and_the_newest_of_equal_matches_is_first() {
    let home = two();
    let claude = format!("claude:{A}");
    let codex = format!("codex:{B}");
    assert_eq!(home.keys("export"), vec![codex.clone(), claude.clone()]);
    assert_eq!(home.keys("export twice"), vec![codex.clone()]);
    // Both words in one message come before words that are spread out.
    assert_eq!(
        home.keys("invoice export"),
        vec![claude.clone(), codex.clone()]
    );
    assert_eq!(home.keys("export nowhere"), Vec::<String>::new());
    assert_eq!(home.keys("INVOI"), vec![codex.clone(), claude.clone()]);
    assert_eq!(home.keys("  \"'* "), Vec::<String>::new());

    let only = |agent| SearchQuery {
        words: "export".into(),
        agent: Some(agent),
        ..SearchQuery::default()
    };
    assert_eq!(home.ask(only(AgentKind::Codex)), vec![codex.clone()]);
    let project = SearchQuery {
        words: "export".into(),
        project: Some("shop".into()),
        ..SearchQuery::default()
    };
    assert_eq!(home.ask(project), vec![claude.clone()]);
    let since = SearchQuery {
        words: "export".into(),
        since: Some("2026-12-02T00:00:00Z".parse().unwrap()),
        ..SearchQuery::default()
    };
    assert_eq!(home.ask(since), vec![codex]);
}

#[test]
fn a_hit_has_its_title_folder_and_two_marked_lines() {
    let home = two();
    let found = home
        .index
        .search(&SearchQuery {
            words: "empty".into(),
            ..SearchQuery::default()
        })
        .unwrap();
    let hit = &found.hits[0];
    assert_eq!(hit.title, "Invoice export fix");
    assert_eq!(
        (hit.project.as_str(), hit.folder.as_str()),
        ("shop", "/work/shop")
    );
    assert_eq!(hit.lines.len(), 2);
    let marked: Vec<&str> = hit.lines[0]
        .iter()
        .filter(|s| s.mark)
        .map(|s| s.text.as_str())
        .collect();
    assert_eq!(marked, vec!["empty"]);
}

#[test]
fn commands_output_thoughts_and_injected_text_are_not_searched_unless_asked() {
    let home = two();
    for word in ["stacktraceword", "make", "secretthought", "injectedword"] {
        assert!(home.keys(word).is_empty(), "{word}");
    }
    let asked = |words: &str| SearchQuery {
        words: words.into(),
        in_output: true,
        ..SearchQuery::default()
    };
    assert_eq!(home.ask(asked("stacktraceword")).len(), 1);
    assert_eq!(home.ask(asked("make")).len(), 1);
    assert!(home.ask(asked("secretthought")).is_empty());
}

#[test]
fn hebrew_is_found_behind_prefixes_and_without_vowel_points() {
    let home = Home::new();
    append(
        &home.claude(A),
        &[owner(
            "תקן את החשבונית שבמערכת, שָׁלוֹם",
            "2026-12-01T10:00:00Z",
        )],
    );
    home.update();
    for word in ["חשבונית", "מערכת", "שלום", "את"] {
        assert_eq!(home.keys(word).len(), 1, "{word}");
    }
    let found = home
        .index
        .search(&SearchQuery {
            words: "שלום".into(),
            ..SearchQuery::default()
        })
        .unwrap();
    assert!(found.hits[0].lines[0].iter().any(|s| s.mark));
}

#[test]
fn only_what_was_added_is_read_and_a_half_written_line_waits() {
    let home = two();
    let path = home.claude(A);
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .open(&path)
        .unwrap();
    let line = owner("now the pagination", "2026-12-03T10:00:00Z").to_string();
    let (head, tail) = line.split_at(line.len() / 2);
    write!(file, "{head}").unwrap();
    home.update();
    assert!(home.keys("pagination").is_empty());
    writeln!(file, "{tail}").unwrap();
    home.update();
    assert_eq!(home.keys("pagination"), vec![format!("claude:{A}")]);
    // Read once: a second look does not add it again.
    home.update();
    let view = home
        .index
        .conversation(&SearchConversation {
            key: format!("claude:{A}"),
            words: "pagination".into(),
            ..SearchConversation::default()
        })
        .unwrap()
        .unwrap();
    assert_eq!(view.matches.len(), 1);
}

#[test]
fn a_line_of_20_mb_is_passed_over_and_what_follows_is_read() {
    let home = Home::new();
    let path = home.claude(A);
    append(&path, &[owner("before", "2026-12-01T10:00:00Z")]);
    append(&path, &[result(&"x ".repeat(10 * 1024 * 1024))]);
    append(&path, &[owner("after", "2026-12-01T10:00:05Z")]);
    home.update();
    assert_eq!(home.keys("before after").len(), 1);
}

#[test]
fn a_deleted_original_stays_findable_and_is_marked_gone() {
    let home = two();
    std::fs::remove_file(home.claude(A)).unwrap();
    home.update();
    let found = home
        .index
        .search(&SearchQuery {
            words: "empty".into(),
            ..SearchQuery::default()
        })
        .unwrap();
    assert!(found.hits[0].gone);
    home.index.clear().unwrap();
    assert!(home.keys("empty").is_empty());
    home.update();
    assert_eq!(home.keys("slow").len(), 1);
}

#[test]
fn a_file_that_was_written_anew_is_indexed_again() {
    let home = two();
    std::fs::write(
        home.claude(A),
        format!(
            "{}\n",
            owner("something else entirely", "2026-12-04T10:00:00Z")
        ),
    )
    .unwrap();
    home.update();
    assert!(home.keys("empty").is_empty());
    assert_eq!(home.keys("entirely").len(), 1);
}

#[test]
fn a_conversation_is_read_in_pages_around_a_match() {
    let home = Home::new();
    let lines: Vec<Value> = (0..200)
        .map(|n| owner(&format!("message number {n}"), "2026-12-01T10:00:00Z"))
        .collect();
    append(&home.claude(A), &lines);
    append(&home.claude(A), &[result("hidden output")]);
    home.update();
    let view = home
        .index
        .conversation(&SearchConversation {
            key: format!("claude:{A}"),
            words: "150".into(),
            around: Some(150),
            count: Some(20),
            ..SearchConversation::default()
        })
        .unwrap()
        .unwrap();
    assert_eq!(view.matches, vec![150]);
    assert_eq!(view.messages.len(), 20);
    assert!(view.earlier && view.later);
    assert!(view.messages.iter().any(|m| m.n == 150));
    assert!(view.messages.iter().all(|m| m.kind == MessageKind::Owner));
}

#[test]
fn the_index_is_for_the_owner_only() {
    use std::os::unix::fs::PermissionsExt;
    let home = two();
    for name in ["search.db", "search.db-wal"] {
        let meta = std::fs::metadata(home.dir.path().join(name)).unwrap();
        assert_eq!(meta.permissions().mode() & 0o777, 0o600, "{name}");
    }
}

/// How often `word` is in the one conversation that has it.
fn times(home: &Home, word: &str) -> usize {
    let keys = home.keys(word);
    assert_eq!(keys.len(), 1, "{keys:?}");
    home.index
        .conversation(&SearchConversation {
            key: keys[0].clone(),
            words: word.into(),
            ..SearchConversation::default()
        })
        .unwrap()
        .unwrap()
        .matches
        .len()
}

#[test]
fn a_file_that_comes_back_or_moves_does_not_double_the_conversation() {
    let home = two();
    let path = home.claude(A);
    let aside = home.dir.path().join("aside.jsonl");
    std::fs::rename(&path, &aside).unwrap();
    home.update();
    std::fs::rename(&aside, &path).unwrap();
    home.update();
    assert_eq!(times(&home, "empty"), 1);

    let moved = home.dir.path().join("claude/projects/-work-other");
    std::fs::create_dir_all(&moved).unwrap();
    std::fs::rename(&path, moved.join(format!("{A}.jsonl"))).unwrap();
    home.update();
    assert_eq!(times(&home, "empty"), 1);

    // A whole root that is away for one look.
    let root = home.dir.path().join("claude");
    let away = home.dir.path().join("away");
    std::fs::rename(&root, &away).unwrap();
    home.update();
    std::fs::rename(&away, &root).unwrap();
    home.update();
    assert_eq!(times(&home, "empty"), 1);
    let found = home
        .index
        .search(&SearchQuery {
            words: "empty".into(),
            ..SearchQuery::default()
        })
        .unwrap();
    assert!(!found.hits[0].gone);
}

#[test]
fn a_rewrite_that_keeps_the_beginning_is_noticed() {
    let home = Home::new();
    let start = owner(&"same beginning ".repeat(40), "2026-12-01T10:00:00Z");
    let write = |last: &str| {
        let line = owner(last, "2026-12-01T10:00:01Z");
        std::fs::write(home.claude(A), format!("{start}\n{line}\n")).unwrap();
    };
    write("walrus");
    home.update();
    write("a longer pelican");
    home.update();
    assert!(home.keys("walrus").is_empty());
    assert_eq!(times(&home, "pelican"), 1);
}

#[test]
fn every_word_of_a_long_query_counts() {
    let home = two();
    let mut words = "export ".repeat(3);
    words.push_str("the now handles empty rows done and tested please fix invoice");
    assert_eq!(home.keys(&words).len(), 1);
    words.push_str(" nowhere");
    assert!(home.keys(&words).is_empty());
}

#[test]
fn control_characters_do_not_reach_the_panels() {
    let home = Home::new();
    append(
        &home.claude(A),
        &[
            owner("red \u{1b}[31mwalrus\u{1b}[0m\u{7}", "2026-12-01T10:00:00Z"),
            json!({"type": "custom-title", "customTitle": "A\u{1b}[1m title"}),
        ],
    );
    home.update();
    let found = home
        .index
        .search(&SearchQuery {
            words: "walrus".into(),
            ..SearchQuery::default()
        })
        .unwrap();
    let view = home
        .index
        .conversation(&SearchConversation {
            key: found.hits[0].key.clone(),
            ..SearchConversation::default()
        })
        .unwrap()
        .unwrap();
    let said: String = found.hits[0].lines[0]
        .iter()
        .chain(&view.messages[0].text)
        .map(|s| s.text.as_str())
        .collect();
    assert_eq!(said, "red walrusred walrus");
    assert_eq!(view.title, "A title");
}

#[test]
fn two_that_fill_one_index_at_once_keep_each_message_once() {
    for _ in 0..5 {
        let home = Home::new();
        let lines: Vec<Value> = (0..3000)
            .map(|n| owner(&format!("walrus {n}"), "2026-12-01T10:00:00Z"))
            .collect();
        append(&home.claude(A), &lines);
        let other = Index::open(&home.dir.path().join("search.db")).unwrap();
        let roots = home.roots();
        std::thread::scope(|s| {
            let second = s.spawn(|| other.update(&roots, &mut |_| true));
            home.update();
            second.join().unwrap().unwrap();
        });
        assert_eq!(times(&home, "walrus"), 3000);
    }
}

#[test]
fn what_the_owner_said_is_given_for_the_folders_asked_about() {
    let home = two();
    append(
        &home.claude(A),
        &[
            owner("never commit to main here", "2026-12-03T10:00:00Z"),
            owner("ok then", "2026-12-04T10:00:00Z"),
        ],
    );
    home.update();
    let since = "2026-12-01T00:00:00Z".parse().unwrap();
    let said = |folders: &[&str]| {
        let folders: Vec<String> = folders.iter().map(|f| f.to_string()).collect();
        let found = home.index.owner_messages(&folders, since).unwrap();
        found
            .into_iter()
            .map(|m| (m.agent, m.text))
            .collect::<Vec<_>>()
    };
    // Newest first; the first message of a conversation is its task, not a correction.
    assert_eq!(
        said(&["/work/shop", "/work/billing"]),
        [
            (AgentKind::Claude, "ok then".to_string()),
            (AgentKind::Claude, "never commit to main here".to_string()),
        ]
    );
    assert!(said(&["/work/billing"]).is_empty());
    // A folder below one that was asked about belongs to it.
    assert_eq!(said(&["/work"]).len(), 2);
    let later = "2026-12-03T12:00:00Z".parse().unwrap();
    let folders = ["/work/shop".to_string()];
    assert_eq!(home.index.owner_messages(&folders, later).unwrap().len(), 1);
}

fn codex_item(kind: &str, text: &str, at: &str) -> Value {
    json!({"type": "event_msg", "timestamp": at, "payload": {"type": "item_completed",
           "item": {"type": kind, "content": [{"type": "text", "text": text}]}}})
}

fn codex_log(home: &Home, id: &str, lines: &[Value]) {
    let dir = home.dir.path().join("codex/sessions/2026/12/02");
    std::fs::create_dir_all(&dir).unwrap();
    append(&dir.join(format!("rollout-2026-12-02-{id}.jsonl")), lines);
}

const C: &str = "cccccccc-0000-0000-0000-000000000003";

/// An index with a gone Claude conversation, a gone Codex one, and a paginated Codex log of which
/// only the command was read, as a reader before this one left it. Its version is `version`.
fn older_index(version: i64) -> (Home, rusqlite::Connection) {
    let home = Home::new();
    append(&home.claude(A), &[owner("pelican", "2026-12-02T10:00:00Z")]);
    codex_log(
        &home,
        B,
        &[
            json!({"type": "session_meta", "payload": {"id": B, "cwd": "/work/shop"}}),
            json!({"type": "event_msg", "payload": {"type": "user_message", "message": "heron"}}),
        ],
    );
    codex_log(
        &home,
        C,
        &[
            json!({"type": "session_meta", "payload": {"id": C, "cwd": "/work/shop"}}),
            json!({"type": "response_item", "payload": {"type": "function_call",
                   "name": "shell", "arguments": "ls"}}),
            codex_item("UserMessage", "walrus", "2026-12-02T10:00:00Z"),
        ],
    );
    home.update();
    std::fs::remove_file(home.claude(A)).unwrap();
    let day = home.dir.path().join("codex/sessions/2026/12/02");
    std::fs::remove_file(day.join(format!("rollout-2026-12-02-{B}.jsonl"))).unwrap();
    home.update();
    let db = rusqlite::Connection::open(home.dir.path().join("search.db")).unwrap();
    // The words of `walrus` are the second message of its conversation.
    let walrus = "SELECT id FROM messages WHERE text = 'walrus'";
    db.execute_batch(&format!(
        "DELETE FROM words WHERE rowid IN ({walrus});
         DELETE FROM messages WHERE text = 'walrus';
         UPDATE conversations SET messages = 1, first = '' WHERE conversation = '{C}';
         ALTER TABLE conversations DROP COLUMN forked;
         PRAGMA user_version = {version};"
    ))
    .unwrap();
    (home, db)
}

fn found(index: &Index, words: &str) -> usize {
    let query = SearchQuery {
        words: words.into(),
        in_output: true,
        ..SearchQuery::default()
    };
    index.search(&query).unwrap().hits.len()
}

#[test]
fn an_index_of_an_older_reader_reads_codex_logs_again_and_keeps_the_rest() {
    let (home, db) = older_index(0);
    let index = Index::open(&home.dir.path().join("search.db")).unwrap();
    // Nothing is thrown away before a file is read.
    for words in ["pelican", "heron", "ls"] {
        assert_eq!(found(&index, words), 1, "{words}");
    }
    index.update(&home.roots(), &mut |_| true).unwrap();
    for words in ["pelican", "heron", "ls", "walrus"] {
        assert_eq!(found(&index, words), 1, "{words}");
    }
    let messages: i64 = db
        .query_row("SELECT count(*) FROM messages", [], |r| r.get(0))
        .unwrap();
    assert_eq!(messages, 4);
}

#[test]
fn an_index_of_a_newer_reader_is_left_alone() {
    let (home, db) = older_index(99);
    db.execute_batch("ALTER TABLE conversations ADD COLUMN forked INTEGER NOT NULL DEFAULT 0;")
        .unwrap();
    let index = Index::open(&home.dir.path().join("search.db")).unwrap();
    index.update(&home.roots(), &mut |_| true).unwrap();
    assert_eq!((found(&index, "heron"), found(&index, "walrus")), (1, 0));
    let version: i64 = db
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap();
    assert_eq!(version, 99);
}

#[test]
fn the_first_words_of_the_owner_in_a_fork_are_no_task() {
    let home = Home::new();
    codex_log(
        &home,
        B,
        &[
            json!({"type": "session_meta", "payload": {"id": B, "cwd": "/work/shop",
                   "history_base": {"thread_id": A, "end_ordinal_exclusive": 9}}}),
            codex_item("UserMessage", "not that way", "2026-12-02T10:00:00Z"),
        ],
    );
    home.update();
    let since = "2026-12-01T00:00:00Z".parse().unwrap();
    let folders = ["/work/shop".to_string()];
    let said = home.index.owner_messages(&folders, since).unwrap();
    let texts: Vec<&str> = said.iter().map(|m| m.text.as_str()).collect();
    assert_eq!(texts, ["not that way"]);
}
