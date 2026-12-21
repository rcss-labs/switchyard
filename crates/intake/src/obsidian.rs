//! Export of a session's notes to an Obsidian vault folder.

use crate::error::IntakeError;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use switchyard_proto::model::{AgentKind, Note, NoteKind, Session};

const MAX_NAME_CHARS: usize = 80;

/// Writes `<dir>/<YYYY-MM-DD> <name>.md` and returns the path. An existing file
/// is never overwritten; a numeric suffix is added instead.
pub fn export(dir: &Path, session: &Session, notes: &[Note]) -> Result<PathBuf, IntakeError> {
    if dir.as_os_str().is_empty() {
        return Err(IntakeError::Config(
            "obsidian export directory is not set".into(),
        ));
    }
    std::fs::create_dir_all(dir)?;
    let stem = format!(
        "{} {}",
        session.created_at.format("%Y-%m-%d"),
        sanitize_file_name(&session.name)
    );
    let content = render(session, notes);
    for n in 1..1000 {
        let file_name = if n == 1 {
            format!("{stem}.md")
        } else {
            format!("{stem} ({n}).md")
        };
        let path = dir.join(file_name);
        // create_new makes the existence check and the creation atomic.
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut file) => {
                file.write_all(content.as_bytes())?;
                return Ok(path);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.into()),
        }
    }
    Err(IntakeError::Invalid(
        "too many exports with the same name".into(),
    ))
}

/// Keeps names safe for every filesystem and for Obsidian links.
pub fn sanitize_file_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '#' | '^' | '[' | ']' => '-',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect();
    let collapsed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    let trimmed: String = collapsed
        .chars()
        .take(MAX_NAME_CHARS)
        .collect::<String>()
        .trim_matches(|c| c == '.' || c == ' ' || c == '-')
        .to_string();
    if trimmed.is_empty() {
        "Untitled agent".to_string()
    } else {
        trimmed
    }
}

/// A YAML double-quoted scalar (JSON strings are valid YAML).
fn yaml(value: &str) -> String {
    serde_json::Value::String(value.to_string()).to_string()
}

fn render(session: &Session, notes: &[Note]) -> String {
    let agent = match session.agent {
        AgentKind::Claude => "claude",
        AgentKind::Codex => "codex",
    };
    let mut out = String::from("---\n");
    let mut field = |key: &str, value: Option<&str>| {
        if let Some(value) = value {
            out.push_str(&format!("{key}: {}\n", yaml(value)));
        }
    };
    field("source", session.source_item_id.as_deref());
    field("repo", session.repo_path.as_deref());
    field("branch", session.branch.as_deref());
    field("pr", session.pr_url.as_deref());
    field("agent", Some(agent));
    field("session", Some(&session.id));
    out.push_str(&format!(
        "created: {}\n---\n\n",
        session.created_at.to_rfc3339()
    ));
    out.push_str(&format!("# {}\n", sanitize_heading(&session.name)));

    for (kind, heading) in [
        (NoteKind::Plan, "Plan"),
        (NoteKind::Decision, "Decisions"),
        (NoteKind::Summary, "Summary"),
    ] {
        let bodies: Vec<&Note> = notes.iter().filter(|n| n.kind == kind).collect();
        if bodies.is_empty() {
            continue;
        }
        out.push_str(&format!("\n## {heading}\n"));
        for note in bodies {
            out.push_str(&format!("\n{}\n", note.body.trim_end()));
        }
    }
    out
}

fn sanitize_heading(name: &str) -> String {
    let line = name.split(['\r', '\n']).collect::<Vec<_>>().join(" ");
    if line.trim().is_empty() {
        "Untitled agent".into()
    } else {
        line.trim().to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{TimeZone, Utc};
    use std::collections::BTreeMap;
    use switchyard_proto::model::{SessionState, TokenUsage, WorkspaceKind};

    fn session(name: &str) -> Session {
        Session {
            id: "s1".into(),
            name: name.into(),
            source_item_id: Some("jira:DO-4631".into()),
            agent: AgentKind::Claude,
            host: "local".into(),
            workspace_kind: WorkspaceKind::Worktree,
            path: "/w".into(),
            repo_path: Some("/repos/infra".into()),
            branch: Some("DO-4631-dev".into()),
            base_branch: Some("main".into()),
            graduated_to: None,
            tmux_target: "t".into(),
            policy: "balanced".into(),
            overrides: BTreeMap::new(),
            state: SessionState::Done,
            waiting_reason: None,
            pr_url: Some("https://github.com/o/r/pull/9".into()),
            created_at: Utc.with_ymd_and_hms(2026, 3, 4, 10, 0, 0).unwrap(),
            ended_at: None,
            usage: TokenUsage::default(),
        }
    }

    fn note(kind: NoteKind, body: &str) -> Note {
        Note {
            id: "n".into(),
            session_id: "s1".into(),
            kind,
            body: body.into(),
            exported: false,
            created_at: Utc::now(),
        }
    }

    #[test]
    fn writes_frontmatter_and_note_sections() {
        let dir = tempfile::tempdir().unwrap();
        let path = export(
            dir.path(),
            &session("Migrate DB"),
            &[
                note(NoteKind::Summary, "all done"),
                note(NoteKind::Plan, "step 1"),
            ],
        )
        .unwrap();
        assert_eq!(path.file_name().unwrap(), "2026-03-04 Migrate DB.md");
        let text = std::fs::read_to_string(path).unwrap();
        assert!(text.starts_with("---\nsource: \"jira:DO-4631\"\nrepo: \"/repos/infra\"\nbranch: \"DO-4631-dev\"\npr: \"https://github.com/o/r/pull/9\"\nagent: \"claude\"\n"));
        assert!(text.find("## Plan").unwrap() < text.find("## Summary").unwrap());
        assert!(text.contains("step 1") && text.contains("all done"));
    }

    #[test]
    fn hostile_name_cannot_escape_the_directory() {
        let dir = tempfile::tempdir().unwrap();
        let path = export(dir.path(), &session("../../etc/passwd\n[[x]]"), &[]).unwrap();
        assert_eq!(path.parent().unwrap(), dir.path());
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        assert!(
            !name.contains('/') && !name.contains('[') && !name.contains(".."),
            "{name}"
        );
    }

    #[test]
    fn never_overwrites_an_existing_export() {
        let dir = tempfile::tempdir().unwrap();
        let first = export(dir.path(), &session("Same"), &[note(NoteKind::Plan, "one")]).unwrap();
        let second = export(dir.path(), &session("Same"), &[note(NoteKind::Plan, "two")]).unwrap();
        assert_ne!(first, second);
        assert!(second
            .file_name()
            .unwrap()
            .to_string_lossy()
            .ends_with("Same (2).md"));
        assert!(std::fs::read_to_string(first).unwrap().contains("one"));
    }

    #[test]
    fn frontmatter_values_are_quoted_against_injection() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = session("x");
        s.branch = Some("a\"\n---\nevil: true".into());
        let path = export(dir.path(), &s, &[]).unwrap();
        let text = std::fs::read_to_string(path).unwrap();
        let front = text.split("\n---\n").next().unwrap();
        assert!(!front.contains("\nevil: true"));
    }

    #[test]
    fn empty_name_gets_default() {
        assert_eq!(sanitize_file_name("  ../  "), "Untitled agent");
    }
}
