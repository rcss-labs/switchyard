//! Every test uses a temporary home; the real `~/.claude` and `~/.codex` are never touched.

use super::*;
use std::fs;
use std::os::unix::fs::{symlink, MetadataExt, PermissionsExt};
use std::path::Path;

struct Rig {
    _dir: tempfile::TempDir,
    root: PathBuf,
    files: ToolFiles,
}

impl Rig {
    fn home(&self) -> PathBuf {
        self.root.join("home")
    }
    fn claude(&self) -> PathBuf {
        self.home().join(".claude")
    }
    fn backups(&self) -> PathBuf {
        self.root.join("data/tool-files-backup")
    }
}

fn rig() -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let root = fs::canonicalize(dir.path()).unwrap();
    fs::create_dir_all(root.join("home/.claude")).unwrap();
    fs::create_dir_all(root.join("data")).unwrap();
    let files = ToolFiles::new(root.join("home"), root.join("data/tool-files-backup"));
    Rig {
        _dir: dir,
        root,
        files,
    }
}

fn mode(path: &Path) -> u32 {
    fs::metadata(path).unwrap().permissions().mode() & 0o7777
}

fn ids(files: &[ToolFile]) -> Vec<String> {
    files.iter().map(|f| f.id.clone()).collect()
}

fn find<'a>(files: &'a [ToolFile], id: &str) -> &'a ToolFile {
    files
        .iter()
        .find(|f| f.id == id)
        .unwrap_or_else(|| panic!("{id} not listed: {:?}", ids(files)))
}

fn mkfifo(path: &Path) {
    let c = std::ffi::CString::new(path.to_str().unwrap()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
}

// ---- the set of files ----

#[test]
fn the_four_fixed_files_are_listed_even_when_nothing_exists() {
    let rig = rig();
    fs::remove_dir(rig.claude()).unwrap();
    let files = rig.files.list();
    assert_eq!(
        ids(&files),
        [
            "claude/CLAUDE.md",
            "claude/settings.json",
            "codex/AGENTS.md",
            "codex/config.toml"
        ]
    );
    assert!(files.iter().all(|f| !f.exists && f.problem.is_none()));
    assert_eq!(
        find(&files, "claude/settings.json").path,
        rig.claude().join("settings.json").to_str().unwrap()
    );
    let read = rig.files.read("codex/config.toml").unwrap();
    assert_eq!((read.content.as_str(), read.revision), ("", None));
}

#[test]
fn agents_and_commands_are_found_by_listing_with_one_level_of_namespaces() {
    let rig = rig();
    let c = rig.claude();
    fs::create_dir_all(c.join("agents")).unwrap();
    fs::create_dir_all(c.join("commands/frontend/deeper")).unwrap();
    fs::write(c.join("agents/reviewer.md"), "r").unwrap();
    fs::write(c.join("agents/notes.txt"), "x").unwrap();
    fs::write(c.join("agents/.hidden.md"), "x").unwrap();
    fs::write(c.join("commands/ship.md"), "s").unwrap();
    fs::write(c.join("commands/frontend/lint.md"), "l").unwrap();
    fs::write(c.join("commands/frontend/deeper/no.md"), "n").unwrap();
    let files = rig.files.list();
    let listed = ids(&files);
    assert!(listed.contains(&"claude/agents/reviewer.md".to_string()));
    assert!(listed.contains(&"claude/commands/ship.md".to_string()));
    assert!(listed.contains(&"claude/commands/frontend/lint.md".to_string()));
    assert_eq!(listed.len(), 4 + 3, "{listed:?}");
    let lint = find(&files, "claude/commands/frontend/lint.md");
    assert_eq!(lint.name, "frontend/lint");
    assert_eq!(lint.kind, switchyard_proto::ToolFileKind::Command);
    assert_eq!(
        rig.files
            .read("claude/commands/frontend/lint.md")
            .unwrap()
            .content,
        "l"
    );
}

#[test]
fn a_client_cannot_name_a_path() {
    let rig = rig();
    fs::write(rig.root.join("outside.md"), "secret").unwrap();
    fs::create_dir_all(rig.claude().join("agents")).unwrap();
    for id in [
        "claude/agents/../../../outside.md",
        "claude/../outside.md",
        "../outside.md",
        "/etc/passwd",
        "claude/agents//x.md",
        "claude/agents/.x.md",
        "claude/agents/x.txt",
        "claude/agents/a\\b.md",
        "claude/agents/a\0b.md",
        "claude/commands/a/b/c.md",
        "claude/other.md",
        "codex/agents/x.md",
        "claude/agents/",
        "claude",
        "",
        "CLAUDE.md",
        "claude/commands/./x.md",
    ] {
        assert_eq!(
            rig.files.read(id).err(),
            Some(FileError::NotFound),
            "{id:?}"
        );
        assert_eq!(
            rig.files.save(id, "x", None).err(),
            Some(FileError::NotFound),
            "{id:?}"
        );
    }
    assert!(!rig.claude().join("agents/x.md").exists());
}

#[test]
fn a_listed_file_that_does_not_exist_cannot_be_created_by_id() {
    let rig = rig();
    fs::create_dir_all(rig.claude().join("agents")).unwrap();
    assert_eq!(
        rig.files.save("claude/agents/new.md", "x", None).err(),
        Some(FileError::NotFound)
    );
    assert!(!rig.claude().join("agents/new.md").exists());
}

// ---- links and unreadable files ----

#[test]
fn a_symlinked_file_is_read_and_saved_through_its_target_and_the_link_stays() {
    let rig = rig();
    let repo = rig.root.join("dotfiles");
    fs::create_dir_all(&repo).unwrap();
    fs::write(repo.join("claude.md"), "from the repo\n").unwrap();
    fs::set_permissions(repo.join("claude.md"), fs::Permissions::from_mode(0o640)).unwrap();
    symlink(repo.join("claude.md"), rig.claude().join("CLAUDE.md")).unwrap();

    let files = rig.files.list();
    let f = find(&files, "claude/CLAUDE.md");
    assert!(f.exists && f.problem.is_none());
    assert_eq!(f.path, repo.join("claude.md").to_str().unwrap());
    let read = rig.files.read("claude/CLAUDE.md").unwrap();
    assert_eq!(read.content, "from the repo\n");

    rig.files
        .save("claude/CLAUDE.md", "changed\n", read.revision.as_deref())
        .unwrap();
    assert_eq!(
        fs::read_to_string(repo.join("claude.md")).unwrap(),
        "changed\n"
    );
    assert!(fs::symlink_metadata(rig.claude().join("CLAUDE.md"))
        .unwrap()
        .file_type()
        .is_symlink());
    assert_eq!(mode(&repo.join("claude.md")), 0o640);
}

#[test]
fn symlinked_tool_directory_and_agents_folder_are_followed() {
    let rig = rig();
    fs::remove_dir(rig.claude()).unwrap();
    let repo = rig.root.join("dotfiles/claude");
    fs::create_dir_all(repo.join("agents")).unwrap();
    fs::write(repo.join("agents/a.md"), "agent").unwrap();
    fs::write(repo.join("settings.json"), "{}").unwrap();
    symlink(&repo, rig.claude()).unwrap();
    let files = rig.files.list();
    assert!(find(&files, "claude/settings.json").exists);
    assert_eq!(
        find(&files, "claude/agents/a.md").path,
        repo.join("agents/a.md").to_str().unwrap()
    );
    let read = rig.files.read("claude/settings.json").unwrap();
    rig.files
        .save(
            "claude/settings.json",
            "{\"a\": 1}",
            read.revision.as_deref(),
        )
        .unwrap();
    assert_eq!(
        fs::read_to_string(repo.join("settings.json")).unwrap(),
        "{\"a\": 1}"
    );

    // the agents folder itself a link, too
    fs::remove_dir_all(repo.join("agents")).unwrap();
    let elsewhere = rig.root.join("shared-agents");
    fs::create_dir_all(&elsewhere).unwrap();
    fs::write(elsewhere.join("b.md"), "b").unwrap();
    symlink(&elsewhere, repo.join("agents")).unwrap();
    let files = rig.files.list();
    assert_eq!(rig.files.read("claude/agents/b.md").unwrap().content, "b");
    assert!(ids(&files).contains(&"claude/agents/b.md".to_string()));
}

#[test]
fn a_link_that_leads_nowhere_or_to_a_folder_is_a_problem_not_an_error() {
    let rig = rig();
    symlink(rig.root.join("missing"), rig.claude().join("CLAUDE.md")).unwrap();
    fs::create_dir_all(rig.root.join("adir")).unwrap();
    symlink(rig.root.join("adir"), rig.claude().join("settings.json")).unwrap();
    let files = rig.files.list();
    for id in ["claude/CLAUDE.md", "claude/settings.json"] {
        let f = find(&files, id);
        assert!(f.problem.is_some(), "{id}");
        assert!(matches!(rig.files.read(id), Err(FileError::Invalid(_))));
        assert!(matches!(
            rig.files.save(id, "{}", None),
            Err(FileError::Invalid(_)) | Err(FileError::Conflict(_))
        ));
    }
    assert!(fs::symlink_metadata(rig.claude().join("CLAUDE.md"))
        .unwrap()
        .file_type()
        .is_symlink());
}

#[test]
fn a_pipe_is_listed_with_a_problem_and_never_blocks() {
    let rig = rig();
    fs::create_dir_all(rig.claude().join("agents")).unwrap();
    mkfifo(&rig.claude().join("agents/pipe.md"));
    mkfifo(&rig.root.join("realpipe"));
    symlink(
        rig.root.join("realpipe"),
        rig.claude().join("agents/linked.md"),
    )
    .unwrap();
    mkfifo(&rig.claude().join("CLAUDE.md"));
    let files = rig.files.list();
    for id in [
        "claude/agents/pipe.md",
        "claude/agents/linked.md",
        "claude/CLAUDE.md",
    ] {
        assert!(find(&files, id).problem.is_some(), "{id}");
        assert!(
            matches!(rig.files.read(id), Err(FileError::Invalid(_))),
            "{id}"
        );
        assert!(rig.files.save(id, "x", None).is_err(), "{id}");
    }
}

#[test]
fn text_that_is_too_large_or_not_utf8_cannot_be_read_or_saved() {
    let rig = rig();
    fs::write(rig.claude().join("CLAUDE.md"), vec![b'a'; 1024 * 1024 + 1]).unwrap();
    fs::write(rig.claude().join("settings.json"), [0xff, 0xfe, b'{']).unwrap();
    let files = rig.files.list();
    for id in ["claude/CLAUDE.md", "claude/settings.json"] {
        assert!(find(&files, id).problem.is_some(), "{id}");
        assert!(matches!(rig.files.read(id), Err(FileError::Invalid(_))));
    }
    assert!(rig.files.save("claude/settings.json", "{}", None).is_err());
    assert_eq!(
        fs::read(rig.claude().join("settings.json")).unwrap(),
        [0xff, 0xfe, b'{']
    );
    // exactly 1 MiB is fine
    fs::write(rig.claude().join("CLAUDE.md"), vec![b'a'; 1024 * 1024]).unwrap();
    assert!(rig.files.read("claude/CLAUDE.md").is_ok());
}

#[test]
fn a_file_owned_by_someone_else_is_not_read_or_saved() {
    let rig = rig();
    // /etc/hosts is owned by root on macOS and Linux; tests do not run as root.
    let hosts = Path::new("/etc/hosts");
    if fs::metadata(hosts).map(|m| m.uid()).unwrap_or(0) == unsafe { libc::geteuid() } {
        return;
    }
    symlink(hosts, rig.claude().join("CLAUDE.md")).unwrap();
    let files = rig.files.list();
    assert!(find(&files, "claude/CLAUDE.md").problem.is_some());
    assert!(matches!(
        rig.files.read("claude/CLAUDE.md"),
        Err(FileError::Invalid(_))
    ));
    assert!(rig.files.save("claude/CLAUDE.md", "x", None).is_err());
}

#[test]
fn a_symlinked_tool_directory_of_another_owner_is_refused() {
    let rig = rig();
    fs::remove_dir(rig.claude()).unwrap();
    let foreign = Path::new("/var/empty");
    if !foreign.is_dir() || fs::metadata(foreign).unwrap().uid() == unsafe { libc::geteuid() } {
        return;
    }
    symlink(foreign, rig.claude()).unwrap();
    let files = rig.files.list();
    assert!(find(&files, "claude/settings.json").problem.is_some());
    assert!(rig.files.save("claude/settings.json", "{}", None).is_err());
}

// ---- saving ----

#[test]
fn save_returns_the_new_content_and_revision_and_preserves_bytes_exactly() {
    let rig = rig();
    let first = rig.files.read("claude/CLAUDE.md").unwrap();
    assert_eq!(first.revision, None);
    let text = "line one\r\nline two\r\n\r\nno final newline";
    let saved = rig.files.save("claude/CLAUDE.md", text, None).unwrap();
    assert_eq!(
        fs::read(rig.claude().join("CLAUDE.md")).unwrap(),
        text.as_bytes()
    );
    assert_eq!(saved.content, text);
    assert!(saved.file.exists);
    let again = rig.files.read("claude/CLAUDE.md").unwrap();
    assert_eq!(again.revision, saved.revision);
    assert!(saved.revision.is_some());
    // saving the same bytes yields the same revision, other bytes another one
    let next = rig
        .files
        .save("claude/CLAUDE.md", "x\n", saved.revision.as_deref())
        .unwrap();
    assert_ne!(next.revision, saved.revision);
    // no temporary file is left behind
    let names: Vec<_> = fs::read_dir(rig.claude())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, ["CLAUDE.md"]);
}

#[test]
fn a_change_made_elsewhere_is_never_overwritten() {
    let rig = rig();
    let path = rig.claude().join("CLAUDE.md");
    fs::write(&path, "mine").unwrap();
    let read = rig.files.read("claude/CLAUDE.md").unwrap();
    fs::write(&path, "theirs").unwrap();
    assert!(matches!(
        rig.files
            .save("claude/CLAUDE.md", "mine, edited", read.revision.as_deref()),
        Err(FileError::Conflict(_))
    ));
    assert_eq!(fs::read_to_string(&path).unwrap(), "theirs");
    // null revision means the file must not exist
    assert!(matches!(
        rig.files.save("claude/CLAUDE.md", "new", None),
        Err(FileError::Conflict(_))
    ));
    // a revision for a file that is gone
    fs::remove_file(&path).unwrap();
    assert!(matches!(
        rig.files
            .save("claude/CLAUDE.md", "new", read.revision.as_deref()),
        Err(FileError::Conflict(_))
    ));
    assert!(!path.exists());
}

#[test]
fn a_file_replaced_by_a_link_after_it_was_read_is_a_conflict_and_the_target_is_untouched() {
    let rig = rig();
    let path = rig.claude().join("settings.json");
    fs::write(&path, "{}").unwrap();
    let read = rig.files.read("claude/settings.json").unwrap();
    let victim = rig.root.join("victim.json");
    fs::write(&victim, "{\"keep\": true}").unwrap();
    fs::remove_file(&path).unwrap();
    symlink(&victim, &path).unwrap();
    assert!(matches!(
        rig.files.save(
            "claude/settings.json",
            "{\"x\": 1}",
            read.revision.as_deref()
        ),
        Err(FileError::Conflict(_))
    ));
    assert_eq!(fs::read_to_string(&victim).unwrap(), "{\"keep\": true}");
}

#[test]
fn a_link_repointed_after_it_was_read_is_a_conflict() {
    let rig = rig();
    let a = rig.root.join("a.md");
    let b = rig.root.join("b.md");
    fs::write(&a, "a").unwrap();
    fs::write(&b, "b").unwrap();
    let link = rig.claude().join("CLAUDE.md");
    symlink(&a, &link).unwrap();
    let read = rig.files.read("claude/CLAUDE.md").unwrap();
    fs::remove_file(&link).unwrap();
    symlink(&b, &link).unwrap();
    assert!(matches!(
        rig.files
            .save("claude/CLAUDE.md", "edited", read.revision.as_deref()),
        Err(FileError::Conflict(_))
    ));
    assert_eq!(fs::read_to_string(&a).unwrap(), "a");
    assert_eq!(fs::read_to_string(&b).unwrap(), "b");
}

#[test]
fn the_mode_of_an_existing_file_is_kept_and_new_files_are_private() {
    let rig = rig();
    let path = rig.claude().join("CLAUDE.md");
    fs::write(&path, "x").unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o664)).unwrap();
    let read = rig.files.read("claude/CLAUDE.md").unwrap();
    rig.files
        .save("claude/CLAUDE.md", "y", read.revision.as_deref())
        .unwrap();
    assert_eq!(mode(&path), 0o664);
    rig.files.save("claude/settings.json", "{}", None).unwrap();
    assert_eq!(mode(&rig.claude().join("settings.json")), 0o600);
}

#[test]
fn only_the_tool_directory_itself_is_created_and_it_is_private() {
    let rig = rig();
    fs::remove_dir(rig.claude()).unwrap();
    rig.files.save("codex/AGENTS.md", "hello", None).unwrap();
    let codex = rig.home().join(".codex");
    assert_eq!(mode(&codex), 0o700);
    assert_eq!(mode(&codex.join("AGENTS.md")), 0o600);
    // never any other directory
    assert!(!rig.claude().exists());
    assert_eq!(
        rig.files.save("claude/agents/x.md", "x", None).err(),
        Some(FileError::NotFound)
    );
    assert!(!rig.claude().exists());
}

#[test]
fn a_refused_save_does_not_leave_a_new_empty_tool_directory() {
    let rig = rig();
    let codex = rig.home().join(".codex");
    // a revision for a file that does not exist: someone else's idea of it, so a conflict
    assert!(matches!(
        rig.files.save("codex/AGENTS.md", "hello", Some("stale")),
        Err(FileError::Conflict(_))
    ));
    assert!(!codex.exists());
    // bad syntax is refused before anything is made
    assert!(matches!(
        rig.files.save("codex/config.toml", "a = = 1", None),
        Err(FileError::Invalid(_))
    ));
    assert!(!codex.exists());
}

#[test]
fn settings_json_must_be_an_object_not_just_valid_json() {
    let rig = rig();
    fs::write(rig.claude().join("settings.json"), "{\"ok\": 1}").unwrap();
    let current = rig.files.read("claude/settings.json").unwrap();
    for text in ["[]", "\"text\"", "1", "null", "true"] {
        let Err(FileError::Invalid(msg)) =
            rig.files
                .save("claude/settings.json", text, current.revision.as_deref())
        else {
            panic!("{text} was not refused")
        };
        assert!(
            msg.contains("object") && msg.contains("Nothing was saved"),
            "{msg}"
        );
    }
    assert_eq!(
        fs::read_to_string(rig.claude().join("settings.json")).unwrap(),
        "{\"ok\": 1}"
    );
    rig.files
        .save("claude/settings.json", "{}", current.revision.as_deref())
        .unwrap();
}

#[test]
fn bad_json_and_bad_toml_name_the_line_and_leave_the_file_untouched() {
    let rig = rig();
    fs::write(rig.claude().join("settings.json"), "{\"ok\": 1}").unwrap();
    fs::create_dir_all(rig.home().join(".codex")).unwrap();
    fs::write(rig.home().join(".codex/config.toml"), "a = 1\n").unwrap();
    let json = rig.files.read("claude/settings.json").unwrap();
    let toml = rig.files.read("codex/config.toml").unwrap();

    let Err(FileError::Invalid(msg)) = rig.files.save(
        "claude/settings.json",
        "{\n  \"token\": \"sk-secret-value\",\n  oops\n}",
        json.revision.as_deref(),
    ) else {
        panic!("not refused")
    };
    assert!(msg.contains("line 3"), "{msg}");
    assert!(
        !msg.contains("sk-secret-value") && !msg.contains("oops"),
        "{msg}"
    );
    assert_eq!(
        fs::read_to_string(rig.claude().join("settings.json")).unwrap(),
        "{\"ok\": 1}"
    );

    let Err(FileError::Invalid(msg)) = rig.files.save(
        "codex/config.toml",
        "a = 1\napikey = 'sk-secret-value'\nbroken = = 2\n",
        toml.revision.as_deref(),
    ) else {
        panic!("not refused")
    };
    assert!(msg.contains("line 3"), "{msg}");
    assert!(!msg.contains("sk-secret-value"), "{msg}");
    assert_eq!(
        fs::read_to_string(rig.home().join(".codex/config.toml")).unwrap(),
        "a = 1\n"
    );
    assert!(!rig.backups().exists() || fs::read_dir(rig.backups()).unwrap().count() == 0);

    // valid ones go through; markdown is not parsed at all
    rig.files
        .save(
            "codex/config.toml",
            "a = 2\n[t]\nb = \"c\"\n",
            toml.revision.as_deref(),
        )
        .unwrap();
    rig.files
        .save("claude/CLAUDE.md", "{ not json", None)
        .unwrap();
}

#[test]
fn content_over_one_mebibyte_is_refused() {
    let rig = rig();
    let big = "a".repeat(1024 * 1024 + 1);
    assert!(matches!(
        rig.files.save("claude/CLAUDE.md", &big, None),
        Err(FileError::Invalid(_))
    ));
    assert!(!rig.claude().join("CLAUDE.md").exists());
}

// ---- backups ----

#[test]
fn the_previous_content_is_kept_privately_and_only_the_last_ten() {
    let rig = rig();
    let path = rig.claude().join("CLAUDE.md");
    fs::write(&path, "v0").unwrap();
    let mut revision = rig.files.read("claude/CLAUDE.md").unwrap().revision;
    for n in 1..=13 {
        let saved = rig
            .files
            .save("claude/CLAUDE.md", &format!("v{n}"), revision.as_deref())
            .unwrap();
        revision = saved.revision;
    }
    assert_eq!(mode(&rig.backups()), 0o700);
    let mut kept: Vec<(String, String)> = fs::read_dir(rig.backups())
        .unwrap()
        .map(|e| {
            let e = e.unwrap();
            assert_eq!(mode(&e.path()), 0o600);
            (
                e.file_name().to_string_lossy().into_owned(),
                fs::read_to_string(e.path()).unwrap(),
            )
        })
        .collect();
    kept.sort();
    assert_eq!(kept.len(), 10);
    let contents: Vec<_> = kept.iter().map(|(_, c)| c.as_str()).collect();
    assert_eq!(
        contents,
        ["v3", "v4", "v5", "v6", "v7", "v8", "v9", "v10", "v11", "v12"]
    );
}

#[test]
fn backups_of_different_files_do_not_rotate_each_other() {
    let rig = rig();
    for (id, name) in [
        ("claude/CLAUDE.md", "CLAUDE.md"),
        ("claude/settings.json", "settings.json"),
    ] {
        let init = if name == "CLAUDE.md" { "0" } else { "{}" };
        fs::write(rig.claude().join(name), init).unwrap();
        let mut rev = rig.files.read(id).unwrap().revision;
        for n in 0..3 {
            let body = if name == "CLAUDE.md" {
                format!("{n}x")
            } else {
                format!("{{\"a\": {n}}}")
            };
            rev = rig.files.save(id, &body, rev.as_deref()).unwrap().revision;
        }
    }
    assert_eq!(fs::read_dir(rig.backups()).unwrap().count(), 6);
}

#[test]
fn when_the_backup_cannot_be_written_nothing_is_saved() {
    let rig = rig();
    let path = rig.claude().join("CLAUDE.md");
    fs::write(&path, "old").unwrap();
    let read = rig.files.read("claude/CLAUDE.md").unwrap();
    // a file stands where the backup directory must be
    fs::write(rig.backups(), "in the way").unwrap();
    let result = rig
        .files
        .save("claude/CLAUDE.md", "new", read.revision.as_deref());
    assert!(matches!(result, Err(FileError::Internal(_))));
    assert_eq!(fs::read_to_string(&path).unwrap(), "old");
}

#[test]
fn a_new_file_has_nothing_to_back_up() {
    let rig = rig();
    rig.files.save("claude/CLAUDE.md", "first", None).unwrap();
    assert!(!rig.backups().exists() || fs::read_dir(rig.backups()).unwrap().count() == 0);
}

// ---- two saves at once ----

#[test]
fn two_saves_with_the_same_revision_cannot_both_win() {
    let rig = std::sync::Arc::new(rig());
    fs::write(rig.claude().join("CLAUDE.md"), "base").unwrap();
    let revision = rig.files.read("claude/CLAUDE.md").unwrap().revision;
    for round in 0..20 {
        let _ = round;
        fs::write(rig.claude().join("CLAUDE.md"), "base").unwrap();
        let handles: Vec<_> = (0..4)
            .map(|n| {
                let rig = rig.clone();
                let revision = revision.clone();
                std::thread::spawn(move || {
                    rig.files
                        .save(
                            "claude/CLAUDE.md",
                            &format!("writer {n}"),
                            revision.as_deref(),
                        )
                        .is_ok()
                })
            })
            .collect();
        let wins = handles
            .into_iter()
            .map(|h| h.join().unwrap())
            .filter(|w| *w)
            .count();
        assert_eq!(wins, 1);
    }
}
