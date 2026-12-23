//! `SystemKeychain` against a stand-in for `/usr/bin/security`, which prints what the real one does
//! (seen on macOS 26.6).

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use switchyard_secrets::{
    CommandOutput, CommandRunner, CommandSpec, KeychainBackend, Secret, SystemKeychain,
};

#[derive(Clone)]
struct Entry {
    value: Vec<u8>,
    by_tool: bool,
    comment: bool,
}

#[derive(Default)]
struct Tool {
    entries: Mutex<HashMap<String, Entry>>,
    /// Reads that macOS would have asked the owner about.
    questions: Mutex<u32>,
    refuse: bool,
    slow: Option<Duration>,
    argv: Mutex<Vec<String>>,
}

impl Tool {
    fn earlier(&self, account: &str, value: &str, comment: bool) {
        let entry = Entry {
            value: value.into(),
            by_tool: false,
            comment,
        };
        self.entries.lock().unwrap().insert(account.into(), entry);
    }
    fn questions(&self) -> u32 {
        *self.questions.lock().unwrap()
    }
}

fn out(code: i32, stdout: String, stderr: String) -> std::io::Result<CommandOutput> {
    Ok(CommandOutput {
        code: Some(code),
        stdout: Secret::new(stdout),
        stderr,
    })
}

fn shown(value: &[u8]) -> String {
    if value.is_empty() {
        return "password: \n".into();
    }
    let text = String::from_utf8_lossy(value);
    if value
        .iter()
        .all(|b| (0x20..0x7f).contains(b) && *b != b'\\')
    {
        return format!("password: \"{text}\"\n");
    }
    let hex: String = value.iter().map(|b| format!("{b:02X}")).collect();
    format!("password: 0x{hex}  \"...\"\n")
}

impl CommandRunner for Tool {
    fn run(&self, spec: &CommandSpec) -> std::io::Result<CommandOutput> {
        assert_eq!(spec.program, "/usr/bin/security");
        self.argv.lock().unwrap().extend(spec.args.clone());
        if spec.args == ["-i"] {
            let line = spec.stdin.as_ref().unwrap().expose().to_string();
            assert!(line.len() <= 4096, "the tool cuts longer lines");
            let after = |flag: &str| {
                let rest = line.split_once(&format!("{flag} \"")).unwrap().1;
                rest.split_once('"').unwrap().0.to_string()
            };
            let hex = after("-X");
            let value = (0..hex.len())
                .step_by(2)
                .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
                .collect();
            let mut entries = self.entries.lock().unwrap();
            // A changed entry keeps who may read it.
            let by_tool = entries.get(&after("-a")).is_none_or(|e| e.by_tool);
            entries.insert(
                after("-a"),
                Entry {
                    value,
                    by_tool,
                    comment: false,
                },
            );
            return out(0, String::new(), String::new());
        }
        let account = &spec.args[4];
        if spec.args[0] == "delete-generic-password" {
            let gone = self.entries.lock().unwrap().remove(account).is_some();
            return out(if gone { 0 } else { 44 }, String::new(), String::new());
        }
        let Some(entry) = self.entries.lock().unwrap().get(account).cloned() else {
            return out(44, String::new(), String::new());
        };
        let reads = spec.args.iter().any(|a| a == "-g");
        if reads && !entry.by_tool {
            *self.questions.lock().unwrap() += 1;
            std::thread::sleep(self.slow.unwrap_or_default());
            if self.refuse {
                return out(128, String::new(), String::new());
            }
        }
        let desc = if entry.by_tool {
            "\"Switchyard secret\""
        } else {
            "<NULL>"
        };
        let comment = if entry.comment { "\"mine\"" } else { "<NULL>" };
        let attributes = format!(
            "attributes:\n    0x00000007 <blob>=\"svc\"\n    \"desc\"<blob>={desc}\n    \"icmt\"<blob>={comment}\n"
        );
        out(
            0,
            attributes,
            if reads {
                shown(&entry.value)
            } else {
                String::new()
            },
        )
    }
}

fn rig(tool: Tool) -> (Arc<Tool>, Arc<SystemKeychain>) {
    let tool = Arc::new(tool);
    let keychain = SystemKeychain::new(tool.clone()).with_turn_time(Duration::from_millis(100));
    (tool, Arc::new(keychain))
}

fn value(k: &SystemKeychain, account: &str) -> Option<String> {
    k.get("svc", account).unwrap().map(|s| s.expose().into())
}

#[test]
fn a_token_of_an_earlier_version_asks_once_and_never_again() {
    let (tool, k) = rig(Tool::default());
    tool.earlier("jira", "made-up", false);
    assert!(k.exists("svc", "jira").unwrap());
    assert_eq!(tool.questions(), 0, "showing that it is set does not ask");
    for _ in 0..3 {
        assert_eq!(value(&k, "jira").as_deref(), Some("made-up"));
    }
    // the next version is another process with the same tool
    let next = SystemKeychain::new(tool.clone());
    assert_eq!(value(&next, "jira").as_deref(), Some("made-up"));
    assert_eq!(tool.questions(), 1);
}

#[test]
fn an_entry_the_owner_described_is_read_but_left_as_it_is() {
    let (tool, k) = rig(Tool::default());
    tool.earlier("key", "v", true);
    assert_eq!(value(&k, "key").as_deref(), Some("v"));
    assert!(tool.entries.lock().unwrap()["key"].comment);
}

#[test]
fn a_refused_question_is_not_asked_again_until_a_new_value_is_saved() {
    let (tool, k) = rig(Tool {
        refuse: true,
        ..Tool::default()
    });
    tool.earlier("slack", "old", false);
    assert!(k.get("svc", "slack").is_err());
    assert!(k.get("svc", "slack").is_err());
    assert_eq!(tool.questions(), 1);
    k.set("svc", "slack", &Secret::new("new".into())).unwrap();
    assert_eq!(value(&k, "slack").as_deref(), Some("new"));
}

#[test]
fn while_macos_asks_there_is_no_second_question() {
    let slow = Some(Duration::from_millis(600));
    let (tool, k) = rig(Tool {
        slow,
        ..Tool::default()
    });
    tool.earlier("jira", "a", false);
    tool.earlier("slack", "b", false);
    let first = std::thread::spawn({
        let k = k.clone();
        move || value(&k, "jira")
    });
    while tool.questions() == 0 {
        std::thread::sleep(Duration::from_millis(5));
    }
    let e = k.get("svc", "slack").unwrap_err();
    assert!(e.0.contains("waiting for your answer"), "{}", e.0);
    assert_eq!(tool.questions(), 1);
    assert_eq!(first.join().unwrap().as_deref(), Some("a"));
}

#[test]
fn every_value_comes_back_as_it_was_saved_and_none_is_in_argv() {
    let (tool, k) = rig(Tool::default());
    let long = "\u{e4}\u{2713}k".repeat(900);
    for v in [
        "plain",
        "",
        "0x4142",
        "a\\b\"c",
        "line\nline\n",
        "p\u{e4}ss",
        "\"q\"",
        &long,
        "short",
    ] {
        k.set("svc", "item", &Secret::new(v.into())).unwrap();
        assert_eq!(value(&k, "item").as_deref(), Some(v));
        let argv = tool.argv.lock().unwrap();
        assert!(v.is_empty() || !argv.iter().any(|a| a == v), "in argv");
    }
    assert_eq!(
        tool.entries.lock().unwrap().len(),
        1,
        "no part is left behind"
    );
    assert_eq!(value(&k, "missing"), None);
}

#[test]
fn a_long_value_with_a_changed_part_is_an_error_and_not_a_wrong_secret() {
    let (tool, k) = rig(Tool::default());
    k.set("svc", "pem", &Secret::new("x".repeat(4000))).unwrap();
    let mut entries = tool.entries.lock().unwrap();
    entries.get_mut("pem (part 2)").unwrap().value = b"y".to_vec();
    drop(entries);
    assert!(k.get("svc", "pem").unwrap_err().0.contains("incomplete"));
}

#[test]
fn deleting_a_value_saved_in_parts_leaves_nothing_behind() {
    let (tool, k) = rig(Tool::default());
    k.set("svc", "jira", &Secret::new("x".repeat(4000)))
        .unwrap();
    k.set("svc", "slack", &Secret::new("stays".into())).unwrap();
    k.delete("svc", "jira").unwrap();
    assert!(!k.exists("svc", "jira").unwrap());
    let left: Vec<String> = tool.entries.lock().unwrap().keys().cloned().collect();
    assert_eq!(left, ["slack"]);
    k.delete("svc", "jira").unwrap();
}
