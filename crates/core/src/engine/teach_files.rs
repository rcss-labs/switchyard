//! Where a line that agents should know goes: under one heading in `CLAUDE.md` and `AGENTS.md`,
//! so that each tool reads it once.

use std::path::Path;

pub(super) const HEADING: &str = "## From your corrections";
pub(super) const CLAUDE: &str = "CLAUDE.md";
pub(super) const AGENTS: &str = "AGENTS.md";
/// Codex cuts `AGENTS.md` at 32 KiB; from here the owner is told.
pub(super) const LONG: u64 = 24 * 1024;

/// A line as it is compared: without list marker, case, spaces and final punctuation.
pub(super) fn key(line: &str) -> String {
    let line = line.trim();
    let line = ["- ", "* ", "+ "]
        .iter()
        .find_map(|marker| line.strip_prefix(marker))
        .unwrap_or(line);
    let words = line.to_lowercase();
    let words = words.split_whitespace().collect::<Vec<_>>().join(" ");
    words
        .trim_end_matches(['.', '!', '?', ';', ',', ':'])
        .to_string()
}

pub(super) fn has(text: &str, line: &str) -> bool {
    let wanted = key(line);
    text.lines().any(|l| key(l) == wanted)
}

enum There {
    Missing,
    File,
    /// A link to the other of the two.
    Twin,
    /// A link that leads elsewhere, or no file at all: it is left alone.
    Else,
}

fn there(dir: &Path, name: &str, other: &str) -> There {
    let path = dir.join(name);
    match std::fs::symlink_metadata(&path) {
        Err(_) => There::Missing,
        Ok(meta) if meta.is_file() => There::File,
        Ok(meta) if meta.is_symlink() => match std::fs::read_link(&path) {
            Ok(to) if to == Path::new(other) || to == Path::new(".").join(other) => There::Twin,
            _ => There::Else,
        },
        Ok(_) => There::Else,
    }
}

fn imports_agents(text: &str) -> bool {
    text.split_whitespace()
        .any(|word| word == "@AGENTS.md" || word == "@./AGENTS.md")
}

fn targets(dir: &Path) -> Vec<&'static str> {
    match (there(dir, CLAUDE, AGENTS), there(dir, AGENTS, CLAUDE)) {
        (There::Twin, _) => vec![AGENTS],
        (_, There::Twin) => vec![CLAUDE],
        (There::Else, There::Else) => Vec::new(),
        (There::Else, _) => vec![AGENTS],
        (_, There::Else) => vec![CLAUDE],
        // A new `CLAUDE.md` would stop Claude Code from reading `AGENTS.md`.
        (There::Missing, There::File) => vec![AGENTS],
        (There::File, _)
            if std::fs::read_to_string(dir.join(CLAUDE)).is_ok_and(|t| imports_agents(&t)) =>
        {
            vec![AGENTS]
        }
        _ => vec![CLAUDE, AGENTS],
    }
}

/// `text` with the line as a list item under the heading.
fn with(text: &str, line: &str) -> String {
    let mut lines: Vec<&str> = text.lines().collect();
    let item = format!("- {line}");
    match lines.iter().position(|l| l.trim() == HEADING) {
        Some(at) => {
            let end = lines[at + 1..]
                .iter()
                .position(|l| l.starts_with('#'))
                .map_or(lines.len(), |n| at + 1 + n);
            let last = (at..end).rev().find(|i| !lines[*i].trim().is_empty());
            let after = last.unwrap_or(at) + 1;
            if after == at + 1 {
                lines.insert(after, "");
                lines.insert(after + 1, &item);
            } else {
                lines.insert(after, &item);
            }
        }
        None => {
            while lines.last().is_some_and(|l| l.trim().is_empty()) {
                lines.pop();
            }
            if !lines.is_empty() {
                lines.push("");
            }
            lines.extend([HEADING, "", &item]);
        }
    }
    lines.join("\n") + "\n"
}

/// Writes the line into the files of `dir` that do not have it, and names them.
pub(super) fn write(dir: &Path, line: &str) -> std::io::Result<Vec<String>> {
    let mut written = Vec::new();
    for name in targets(dir) {
        let path = dir.join(name);
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(e) => return Err(e),
        };
        if !has(&text, line) {
            std::fs::write(&path, with(&text, line))?;
            written.push(name.to_string());
        }
    }
    Ok(written)
}
