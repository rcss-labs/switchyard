//! What the agent's tool takes settings and instructions from in a routine's own folder. Each run
//! starts there, so what one run or another agent wrote would act in the next one, with its
//! connections: hooks and MCP servers run commands before the agent has said a word.

use super::super::{internal, Engine};
use super::book::Entry;
use ring::digest::{Context, SHA256};
use std::collections::BTreeMap;
use std::io::Read;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use switchyard_proto::{RoutineWorkspace, LOCAL_HOST};

/// By path below the folder: what is there, as a word or a hash.
pub(super) type ToolSettings = BTreeMap<String, String>;

/// Of Claude Code and of Codex: files, and folders with all that is in them.
const READ_BY_TOOLS: [&str; 8] = [
    ".claude",
    ".mcp.json",
    "CLAUDE.md",
    "CLAUDE.local.md",
    "AGENTS.md",
    "AGENTS.override.md",
    ".codex",
    ".agents",
];
const MOST_FILES: usize = 1000;
const MOST_BYTES: u64 = 64 * 1024 * 1024;
const NAMED: usize = 3;
const TOO_MUCH: &str = "The tool settings in the routine's folder are too many or too large to \
                        look at, so no agent is started: make .claude, .codex and .agents smaller.";

/// `None` when there is more than is looked at.
fn tool_settings(folder: &Path) -> Option<ToolSettings> {
    let mut found = ToolSettings::new();
    let mut open: Vec<_> = READ_BY_TOOLS.iter().map(|name| folder.join(name)).collect();
    let mut looked_at = 0;
    let mut bytes_left = MOST_BYTES;
    while let Some(path) = open.pop() {
        let kind = match std::fs::symlink_metadata(&path) {
            Ok(there) => there.file_type(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => {
                found.insert(shown(folder, &path), "unreadable".into());
                continue;
            }
        };
        looked_at += 1;
        if looked_at > MOST_FILES {
            return None;
        }
        let state = if kind.is_dir() {
            match std::fs::read_dir(&path) {
                Ok(inside) => {
                    // One more than allowed is enough to know that it is too much.
                    let inside = inside.flatten().take(MOST_FILES + 1);
                    open.extend(inside.map(|entry| entry.path()));
                    continue;
                }
                Err(_) => "unreadable".into(),
            }
        } else if kind.is_symlink() {
            // Never followed: where it leads is what is compared.
            let target = std::fs::read_link(&path).unwrap_or_default();
            format!("link {}", target.as_os_str().as_bytes().escape_ascii())
        } else if kind.is_file() {
            match hash(&path, &mut bytes_left) {
                Ok(hash) => hash?,
                Err(_) => "unreadable".into(),
            }
        } else {
            "other".into()
        };
        found.insert(shown(folder, &path), state);
    }
    Some(found)
}

/// The path below the folder, in plain characters: an agent may have chosen it.
fn shown(folder: &Path, path: &Path) -> String {
    let below = path.strip_prefix(folder).unwrap_or(path);
    below.as_os_str().as_bytes().escape_ascii().to_string()
}

/// `None` when the file is larger than what is `left` to read.
fn hash(path: &Path, left: &mut u64) -> std::io::Result<Option<String>> {
    // It may have become a link or a pipe since it was looked at.
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    let mut file = file.take(*left + 1);
    let mut context = Context::new(&SHA256);
    let mut part = vec![0; 64 * 1024];
    loop {
        let count = file.read(&mut part)?;
        if count == 0 {
            break;
        }
        if count as u64 > *left {
            return Ok(None);
        }
        *left -= count as u64;
        context.update(&part[..count]);
    }
    let digest = context.finish();
    let hex = digest.as_ref().iter().map(|byte| format!("{byte:02x}"));
    Ok(Some(hex.collect()))
}

/// The sentence for the owner, with the names of what is new, changed or gone.
fn changed(accepted: &ToolSettings, now: &ToolSettings) -> String {
    let all: std::collections::BTreeSet<_> = accepted.keys().chain(now.keys()).collect();
    let differ: Vec<&str> = all
        .into_iter()
        .filter(|name| accepted.get(*name) != now.get(*name))
        .map(String::as_str)
        .collect();
    let mut names = differ[..differ.len().min(NAMED)].join(", ");
    if differ.len() > NAMED {
        names += &format!(" and {} more", differ.len() - NAMED);
    }
    format!("Tool settings in the routine's folder changed, and \"Run now\" accepts them: {names}.")
}

impl Engine {
    /// Before an agent is made: why the owner has to look at the routine's own folder first. A
    /// run by hand is their yes to what they were told of, and to nothing that came after. The
    /// caller holds `routines.starting`.
    pub(super) async fn routine_folder_ready(
        &self,
        entry: &Entry,
        by_hand: bool,
    ) -> Result<(), String> {
        let own = matches!(entry.routine.workspace, RoutineWorkspace::Own);
        if !own || entry.routine.connections.is_empty() {
            return Ok(());
        }
        // With connections a routine runs on this computer.
        let folder = self.routine_folder(LOCAL_HOST, entry.id()).await?;
        let now = tokio::task::spawn_blocking(move || tool_settings(Path::new(&folder)))
            .await
            .map_err(|e| e.to_string())?
            .ok_or(TOO_MUCH)?;
        // As it stands now: the caller has noted the occurrence since it read `entry`.
        let mut entry = self.routine_entry(entry.id()).map_err(|e| e.message)?;
        if entry.tool_settings == now {
            return Ok(());
        }
        let accepts = by_hand && entry.tool_settings_told.as_ref() == Some(&now);
        let why = changed(&entry.tool_settings, &now);
        if accepts {
            entry.tool_settings = now;
            entry.tool_settings_told = None;
        } else {
            entry.tool_settings_told = Some(now);
        }
        let written = self.routines.book.put(&entry).map_err(internal);
        written.map_err(|e| e.message)?;
        match accepts {
            true => Ok(()),
            false => Err(why),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    fn folder() -> tempfile::TempDir {
        tempfile::tempdir().unwrap()
    }

    fn put(folder: &tempfile::TempDir, file: &str, text: &[u8]) {
        let path = folder.path().join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    #[test]
    fn what_a_tool_reads_is_found_and_notes_are_not() {
        let dir = folder();
        assert_eq!(tool_settings(dir.path()), Some(ToolSettings::new()));
        for file in [
            ".agents/skills/a/SKILL.md",
            ".claude/settings.local.json",
            ".codex/config.toml",
            ".mcp.json",
            "AGENTS.md",
            "AGENTS.override.md",
            "CLAUDE.local.md",
            "CLAUDE.md",
        ] {
            let before = tool_settings(dir.path()).unwrap();
            put(&dir, file, b"one");
            let new = tool_settings(dir.path()).unwrap();
            assert!(changed(&before, &new).contains(file), "{file}");
            put(&dir, file, b"two");
            assert_ne!(tool_settings(dir.path()).unwrap(), new, "{file}");
        }
        let before = tool_settings(dir.path());
        put(&dir, "notes.md", b"one");
        put(&dir, ".switchyard/routine.md", b"one");
        assert_eq!(tool_settings(dir.path()), before);
    }

    #[test]
    fn a_link_is_not_followed_and_a_pipe_holds_up_nothing() {
        let (dir, elsewhere) = (folder(), folder());
        put(&elsewhere, "settings.json", b"one");
        symlink(elsewhere.path(), dir.path().join(".claude")).unwrap();
        let pipe = dir.path().join("CLAUDE.md");
        let pipe = std::ffi::CString::new(pipe.as_os_str().as_bytes()).unwrap();
        // SAFETY: a valid path that ends with a zero.
        assert_eq!(unsafe { libc::mkfifo(pipe.as_ptr(), 0o600) }, 0);
        let found = tool_settings(dir.path()).unwrap();
        assert_eq!(
            found.keys().collect::<Vec<_>>(),
            [".claude", "CLAUDE.md"],
            "{found:?}"
        );
    }

    #[test]
    fn too_much_is_not_looked_at() {
        let dir = folder();
        for n in 0..=MOST_FILES {
            put(&dir, &format!(".claude/{n}"), b"");
        }
        assert_eq!(tool_settings(dir.path()), None);
        let dir = folder();
        put(&dir, "CLAUDE.md", b"");
        let large = std::fs::File::create(dir.path().join("CLAUDE.md")).unwrap();
        large.set_len(MOST_BYTES + 1).unwrap();
        assert_eq!(tool_settings(dir.path()), None);
    }

    #[test]
    fn the_sentence_names_a_few_in_plain_characters() {
        let dir = folder();
        for name in ["a\u{202e}b", "c", "d", "e", "f"] {
            put(&dir, &format!(".claude/{name}"), b"");
        }
        let said = changed(&ToolSettings::new(), &tool_settings(dir.path()).unwrap());
        assert!(said.is_ascii(), "{said}");
        assert!(said.ends_with(" and 2 more."), "{said}");
    }
}
