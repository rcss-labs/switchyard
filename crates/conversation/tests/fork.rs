//! What a Codex conversation that was forked is read from. The logs are those of Codex 0.163.0,
//! shortened.

use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use switchyard_conversation::fork::{Broken, Chain};
use switchyard_conversation::{read, Who};
use switchyard_proto::AgentKind;

const PARENT: &str = "01a2bf66-424b-7490-8b4d-c630d89575f8";
const FORK: &str = "01a2bf67-da56-7380-bef8-964ea34fcaad";
const SECOND: &str = "01a2bf68-65ec-7c93-b1c5-0d20ae0821d8";

/// The fixtures, copied so that a test may change them.
struct Logs(tempfile::TempDir);

impl Logs {
    fn new() -> Self {
        Self::of("codex-fork")
    }

    fn of(fixtures: &str) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures")
            .join(fixtures);
        for file in std::fs::read_dir(fixtures).unwrap() {
            let file = file.unwrap();
            std::fs::copy(file.path(), dir.path().join(file.file_name())).unwrap();
        }
        Logs(dir)
    }

    fn files_of(&self, id: &str) -> Vec<PathBuf> {
        std::fs::read_dir(self.0.path())
            .unwrap()
            .map(|file| file.unwrap().path())
            .filter(|path| path.to_string_lossy().ends_with(&format!("-{id}.jsonl")))
            .collect()
    }

    fn file(&self, id: &str) -> PathBuf {
        self.files_of(id).remove(0)
    }

    fn say(&self, id: &str, text: &str) {
        let line = serde_json::json!({"ordinal": 90, "type": "event_msg",
            "payload": {"type": "item_completed",
                "item": {"type": "UserMessage", "content": [{"type": "text", "text": text}]}}});
        let mut file = File::options().append(true).open(self.file(id)).unwrap();
        writeln!(file, "{line}").unwrap();
    }

    /// Replaces text in the first line of a log.
    fn meta(&self, id: &str, from: &str, to: &str) {
        let path = self.file(id);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains(from), "{from}");
        std::fs::write(path, text.replacen(from, to, 1)).unwrap();
    }

    /// What the owner and the agent said in the conversations, and what could not be read.
    fn read(&self, ids: &[&str]) -> (Vec<String>, Option<Broken>) {
        self.read_with(Chain::default(), ids)
    }

    fn read_with(&self, mut chain: Chain, ids: &[&str]) -> (Vec<String>, Option<Broken>) {
        let mut said = Vec::new();
        let mut broken = None;
        for id in ids {
            let pieces = chain
                .pieces(id, &mut |id| self.files_of(id))
                .unwrap_or_default();
            broken = broken.or(pieces.broken);
            for piece in pieces.pieces {
                let mut file = File::open(&piece.path).unwrap();
                file.seek(SeekFrom::Start(piece.from)).unwrap();
                let file = BufReader::new(file.take(piece.to - piece.from));
                read(AgentKind::Codex, file, &mut |entry| {
                    if matches!(entry.who, Who::Owner | Who::Agent) {
                        said.push(entry.text);
                    }
                })
                .unwrap();
            }
        }
        (said, broken)
    }
}

const BEFORE: [&str; 4] = ["hello one", "fixed answer", "after resume", "fixed answer"];

fn with(more: &[&str]) -> Vec<String> {
    BEFORE.iter().chain(more).map(|s| s.to_string()).collect()
}

#[test]
fn a_fork_is_read_with_what_came_before_it() {
    let logs = Logs::new();
    logs.say(PARENT, "the parent goes on");
    let (said, broken) = logs.read(&[FORK]);
    assert_eq!(said, with(&["in the fork", "fixed answer"]));
    assert_eq!(broken, None);
}

#[test]
fn a_parent_and_its_fork_have_no_turn_twice_and_keep_the_parents_later_ones() {
    let logs = Logs::new();
    logs.say(PARENT, "the parent goes on");
    let own = ["in the fork", "fixed answer"];
    let later = ["the parent goes on"];
    let (said, _) = logs.read(&[PARENT, FORK]);
    assert_eq!(said, with(&[later.as_slice(), &own].concat()));
    let (said, _) = logs.read(&[FORK, PARENT]);
    assert_eq!(said, with(&[own.as_slice(), &later].concat()));
}

#[test]
fn a_fork_of_a_fork_is_read_through_both() {
    let logs = Logs::new();
    logs.say(SECOND, "in the second");
    let (said, broken) = logs.read(&[SECOND]);
    assert_eq!(
        said,
        with(&["in the fork", "fixed answer", "in the second"])
    );
    assert_eq!(broken, None);
}

#[test]
fn a_parent_that_is_not_there_is_told_and_the_rest_is_read() {
    let logs = Logs::new();
    std::fs::remove_file(logs.file(PARENT)).unwrap();
    let (said, broken) = logs.read(&[FORK]);
    assert_eq!(said, ["in the fork", "fixed answer"]);
    assert_eq!(broken, Some(Broken::Missing));
}

#[test]
fn a_base_of_another_form_is_told() {
    let logs = Logs::new();
    logs.meta(FORK, "\"thread_id\"", "\"thread\"");
    let (said, broken) = logs.read(&[FORK]);
    assert_eq!(said, ["in the fork", "fixed answer"]);
    assert_eq!(broken, Some(Broken::Unread));
}

#[test]
fn a_byte_offset_that_does_not_fit_gives_way_to_the_ordinal() {
    let length = std::fs::metadata(Logs::new().file(PARENT)).unwrap().len();
    let offset = format!("\"end_byte_offset\":{length}");
    // Beyond the file, and in the middle of a line.
    for wrong in [length + 1000, length - 7] {
        let logs = Logs::new();
        logs.meta(FORK, &offset, &format!("\"end_byte_offset\":{wrong}"));
        logs.say(PARENT, "the parent goes on");
        let (said, broken) = logs.read(&[FORK]);
        assert_eq!(said, with(&["in the fork", "fixed answer"]), "{wrong}");
        assert_eq!(broken, None, "{wrong}");
    }
}

#[test]
fn a_parent_that_ends_before_the_fork_point_is_told() {
    let logs = Logs::new();
    let parent = logs.file(PARENT);
    let text = std::fs::read_to_string(&parent).unwrap();
    let half: String = text.split_inclusive('\n').take(3).collect();
    std::fs::write(parent, half).unwrap();
    let (said, broken) = logs.read(&[FORK]);
    assert_eq!(said, ["in the fork", "fixed answer"]);
    assert_eq!(broken, Some(Broken::Unread));
}

#[test]
fn logs_that_are_forks_of_each_other_end() {
    let logs = Logs::new();
    let base = format!(
        "\"history_base\":{{\"thread_id\":\"{FORK}\",\"end_ordinal_exclusive\":37,\"end_byte_offset\":1}},\"cwd\""
    );
    logs.meta(PARENT, "\"cwd\"", &base);
    let (said, broken) = logs.read(&[FORK]);
    assert_eq!(said, with(&["in the fork", "fixed answer"]));
    assert_eq!(broken, Some(Broken::Unread));
}

#[test]
fn a_byte_offset_at_the_end_of_another_line_gives_way_to_the_ordinal() {
    let logs = Logs::new();
    let text = std::fs::read_to_string(logs.file(PARENT)).unwrap();
    let whole = text.len();
    let earlier: usize = text.split_inclusive('\n').take(4).map(str::len).sum();
    logs.meta(
        FORK,
        &format!("\"end_byte_offset\":{whole}"),
        &format!("\"end_byte_offset\":{earlier}"),
    );
    let (said, broken) = logs.read(&[FORK]);
    assert_eq!(said, with(&["in the fork", "fixed answer"]));
    assert_eq!(broken, None);
}

#[test]
fn a_first_line_that_cannot_be_read_is_told() {
    let logs = Logs::new();
    logs.meta(FORK, "{", "?");
    let (said, broken) = logs.read(&[FORK]);
    assert_eq!(said, ["in the fork", "fixed answer"]);
    assert_eq!(broken, Some(Broken::Unread));
}

#[test]
fn looking_for_the_fork_point_stops_at_the_deadline() {
    let logs = Logs::new();
    // An offset that does not fit: the parent has to be gone through.
    logs.meta(FORK, "\"end_byte_offset\":", "\"end_byte_offset\":9");
    let (said, broken) = logs.read_with(Chain::until(std::time::Instant::now()), &[FORK]);
    assert_eq!(said, ["in the fork", "fixed answer"]);
    assert_eq!(broken, Some(Broken::Unread));
}

#[test]
fn a_garbled_first_line_of_a_log_that_is_no_fork_names_no_fork() {
    let logs = Logs::new();
    logs.meta(PARENT, "{", "?");
    let (said, broken) = logs.read(&[PARENT]);
    assert_eq!(said, with(&[]));
    assert_eq!(broken, None);
}

// A fork that holds a copy of what came before it: of a legacy log, and of a migrated one.
const OLD: &str = "01a2bf86-e04b-7dd1-a361-be63bff3ce45";
const OLD_FORK: &str = "01a2bf87-1edb-78a2-aa11-da6b20121d83";
const COPIED: [&str; 4] = [
    "legacy one",
    "fixed answer",
    "legacy goes on",
    "fixed answer",
];
const COPIED_OWN: [&str; 2] = ["in the legacy fork", "fixed answer"];
const COPYING: [&str; 2] = ["codex-legacy-fork", "codex-migrated-fork"];

fn parent_says(logs: &Logs, text: &str) {
    let line = serde_json::json!({"type": "event_msg",
        "payload": {"type": "user_message", "message": text}});
    let mut file = File::options().append(true).open(logs.file(OLD)).unwrap();
    writeln!(file, "{line}").unwrap();
}

#[test]
fn a_copied_beginning_is_read_once() {
    for fixtures in COPYING {
        let logs = Logs::of(fixtures);
        let whole = [COPIED.as_slice(), &COPIED_OWN].concat();
        let (said, broken) = logs.read(&[OLD_FORK]);
        assert_eq!((said, broken), (owned(&whole), None), "{fixtures}");

        parent_says(&logs, "the parent goes on");
        let later = ["the parent goes on"];
        let (said, _) = logs.read(&[OLD, OLD_FORK]);
        let expected = [COPIED.as_slice(), &later, &COPIED_OWN].concat();
        assert_eq!(said, owned(&expected), "{fixtures}");
        let (said, _) = logs.read(&[OLD_FORK, OLD]);
        let expected = [whole.as_slice(), &later].concat();
        assert_eq!(said, owned(&expected), "{fixtures}");
    }
}

#[test]
fn a_copy_that_holds_its_parent_needs_no_parent_log() {
    let logs = Logs::of("codex-legacy-fork");
    std::fs::remove_file(logs.file(OLD)).unwrap();
    let (said, broken) = logs.read(&[OLD_FORK]);
    assert_eq!(said, owned(&[COPIED.as_slice(), &COPIED_OWN].concat()));
    assert_eq!(broken, None);

    // A migrated copy does not say what it copied.
    let logs = Logs::of("codex-migrated-fork");
    std::fs::remove_file(logs.file(OLD)).unwrap();
    let (_, broken) = logs.read(&[OLD_FORK]);
    assert_eq!(broken, Some(Broken::Missing));
}

#[test]
fn a_fork_without_a_base_that_does_not_copy_its_parent_is_told() {
    let logs = Logs::of("codex-migrated-fork");
    let parent = logs.file(OLD);
    let text = std::fs::read_to_string(&parent).unwrap();
    std::fs::write(parent, text.replace("turn_id\":\"", "turn_id\":\"other-")).unwrap();
    let (said, broken) = logs.read(&[OLD_FORK]);
    assert_eq!(said, owned(&[COPIED.as_slice(), &COPIED_OWN].concat()));
    assert_eq!(broken, Some(Broken::Unread));
}

fn owned(texts: &[&str]) -> Vec<String> {
    texts.iter().map(|s| s.to_string()).collect()
}
