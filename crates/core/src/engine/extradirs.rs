//! Folders the owner's own Claude settings open for writing (a notes folder, say). The sandbox
//! must not let a session write there, so they are read from the owner's settings and the
//! project files the owner consented to, at every launch and resume.

use serde_json::Value;
use std::path::{Component, Path, PathBuf};

pub use switchyard_runner::ops::SettingsFile;

/// The folders found, and one line for each file that could not be understood.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct ExtraDirs {
    pub dirs: Vec<PathBuf>,
    pub problems: Vec<String>,
}

/// How a path in the settings is spelled.
#[derive(Clone, Copy)]
enum Spelling {
    /// A permission rule: `//abs` is absolute, `~/x` is home, `/x` and `./x` are relative to the
    /// folder of the settings file.
    Rule,
    /// A plain path: `/abs` is absolute, `~/x` is home, `./x` and `x` are relative to the folder of
    /// the settings file.
    Plain,
}

fn expand(raw: &str, spelling: Spelling, base: &Path, home: &Path) -> Option<PathBuf> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    let path = if let Some(rest) = raw.strip_prefix("~/") {
        home.join(rest)
    } else if raw == "~" {
        home.to_path_buf()
    } else if let Some(rest) = raw.strip_prefix("//") {
        PathBuf::from(format!("/{rest}"))
    } else if raw.starts_with('/') {
        match spelling {
            Spelling::Plain => PathBuf::from(raw),
            Spelling::Rule => base.join(raw.trim_start_matches('/')),
        }
    } else {
        base.join(raw)
    };
    // Resolve `.` and `..` without touching the disk.
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    out.is_absolute().then_some(out)
}

/// The folders one settings file opens for writing.
pub fn dirs_in(text: &str, settings_dir: &Path, home: &Path) -> Result<Vec<PathBuf>, String> {
    let json: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    let strings = |value: Option<&Value>| -> Vec<String> {
        value
            .and_then(|v| v.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default()
    };
    let perms = json.get("permissions");
    for dir in strings(perms.and_then(|p| p.get("additionalDirectories"))) {
        out.extend(expand(&dir, Spelling::Plain, settings_dir, home));
    }
    for rule in strings(perms.and_then(|p| p.get("allow"))) {
        let inner = ["Edit(", "Write(", "MultiEdit("]
            .iter()
            .find_map(|tool| rule.strip_prefix(tool))
            .and_then(|r| r.strip_suffix(')'));
        if let Some(dir) = inner.and_then(|r| r.strip_suffix("/**")) {
            out.extend(expand(dir, Spelling::Rule, settings_dir, home));
        }
    }
    for dir in strings(
        json.get("sandbox")
            .and_then(|s| s.get("filesystem"))
            .and_then(|f| f.get("allowWrite")),
    ) {
        out.extend(expand(&dir, Spelling::Plain, settings_dir, home));
    }
    Ok(out)
}

/// Reads every file's folders; an unreadable or unparseable file does not stop anything but is
/// reported.
pub fn collect(files: &[SettingsFile], home: &Path) -> ExtraDirs {
    let mut found = ExtraDirs::default();
    for file in files {
        if let Some(error) = &file.error {
            found.problems.push(format!(
                "{} could not be read ({error}): folders it opens for writing are not protected from the agent",
                file.path
            ));
            continue;
        }
        let Some(text) = &file.text else { continue };
        let dir = Path::new(&file.path).parent().unwrap_or(Path::new("/"));
        match dirs_in(text, dir, home) {
            Ok(dirs) => found.dirs.extend(dirs),
            Err(e) => found.problems.push(format!(
                "{} is not valid JSON ({e}): folders it opens for writing are not protected from the agent",
                file.path
            )),
        }
    }
    found.dirs.sort();
    found.dirs.dedup();
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(path: &str, text: &str) -> SettingsFile {
        SettingsFile {
            path: path.into(),
            text: Some(text.into()),
            error: None,
        }
    }

    #[test]
    fn every_way_the_owner_opens_a_folder_is_found_and_expanded_like_claude_does() {
        let home = Path::new("/Users/o");
        let settings = r#"{
          "permissions": {
            "additionalDirectories": ["~/notes", "/abs/extra", "../sibling", "rel/dir"],
            "allow": [
              "Edit(//data/vault/**)", "Write(~/journal/**)", "Edit(/inside/**)",
              "Edit(~/one-file.txt)", "Bash(ls)", "Read(~/not-writable/**)"
            ]
          },
          "sandbox": {"filesystem": {"allowWrite": ["~/scratchpad", "/var/shared", "./local"]}}
        }"#;
        let found = collect(&[file("/Users/o/.claude/settings.json", settings)], home);
        assert!(found.problems.is_empty(), "{:?}", found.problems);
        let expected: Vec<PathBuf> = [
            "/Users/o/notes",
            "/abs/extra",
            "/Users/o/sibling",
            "/Users/o/.claude/rel/dir",
            "/data/vault",
            "/Users/o/journal",
            "/Users/o/.claude/inside",
            "/Users/o/scratchpad",
            "/var/shared",
            "/Users/o/.claude/local",
        ]
        .iter()
        .map(PathBuf::from)
        .collect();
        for dir in &expected {
            assert!(
                found.dirs.contains(dir),
                "{dir:?} missing in {:?}",
                found.dirs
            );
        }
        // a single file, a read rule and a command are not folders
        assert!(!found.dirs.iter().any(|d| d.ends_with("one-file.txt")));
        assert!(!found.dirs.iter().any(|d| d.ends_with("not-writable")));
        assert_eq!(found.dirs.len(), expected.len(), "{:?}", found.dirs);
    }

    #[test]
    fn a_file_that_cannot_be_read_or_parsed_is_reported_and_stops_nothing() {
        let found = collect(
            &[
                file("/Users/o/.claude/settings.json", "{ nope"),
                SettingsFile {
                    path: "/Users/o/.claude/settings.local.json".into(),
                    text: None,
                    error: Some("permission denied".into()),
                },
                file(
                    "/Users/o/proj/.claude/settings.json",
                    r#"{"permissions":{"additionalDirectories":["~/ok"]}}"#,
                ),
                SettingsFile {
                    path: "/Users/o/missing.json".into(),
                    text: None,
                    error: None,
                },
            ],
            Path::new("/Users/o"),
        );
        assert_eq!(found.dirs, vec![PathBuf::from("/Users/o/ok")]);
        assert_eq!(found.problems.len(), 2, "{:?}", found.problems);
        assert!(found.problems[0].contains("settings.json"));
        assert!(found.problems[1].contains("permission denied"));
    }
}
