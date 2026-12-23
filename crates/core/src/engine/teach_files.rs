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

/// The text outside code blocks and code spans, where Claude Code reads no import.
fn prose(text: &str) -> String {
    let mut fenced = false;
    let mut prose = String::new();
    for line in text.lines() {
        let start = line.trim_start();
        if start.starts_with("```") || start.starts_with("~~~") {
            fenced = !fenced;
        } else if !fenced {
            for (n, part) in line.split('`').enumerate() {
                // A span is cut out whole, so that nothing joins across it.
                prose.push_str(if n % 2 == 0 { part } else { "`" });
            }
            prose.push('\n');
        }
    }
    prose
}

/// Whether the text has `@AGENTS.md` as an import, punctuation around it or not.
fn imports_agents(text: &str) -> bool {
    let text = prose(text);
    let word = |c: char| c.is_alphanumeric() || c == '_';
    ["@AGENTS.md", "@./AGENTS.md"].iter().any(|import| {
        text.match_indices(import).any(|(at, _)| {
            let before = text[..at].chars().next_back();
            let mut after = text[at + import.len()..].chars();
            let goes_on = match after.next() {
                Some('.') => after.next().is_some_and(word),
                Some(c) => word(c) || c == '/' || c == '-',
                None => false,
            };
            !before.is_some_and(word) && !goes_on
        })
    })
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
    let end_of_line = if text.contains("\r\n") { "\r\n" } else { "\n" };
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
    lines.join(end_of_line) + end_of_line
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

#[cfg(test)]
mod tests {
    use super::*;

    fn written(claude: &str, agents: Option<&str>) -> (Vec<String>, String, String) {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(CLAUDE), claude).unwrap();
        if let Some(agents) = agents {
            std::fs::write(dir.path().join(AGENTS), agents).unwrap();
        }
        let files = write(dir.path(), "A line.").unwrap();
        let read = |name| std::fs::read_to_string(dir.path().join(name)).unwrap_or_default();
        (files, read(CLAUDE), read(AGENTS))
    }

    #[test]
    fn windows_line_ends_stay() {
        let text = "# Shop\r\n\r\nText.\r\n";
        let (_, claude, _) = written(text, None);
        assert_eq!(claude, format!("{text}\r\n{HEADING}\r\n\r\n- A line.\r\n"));
    }

    #[test]
    fn an_import_next_to_punctuation_is_one_and_code_is_none() {
        for text in [
            "See @AGENTS.md.\n",
            "(@AGENTS.md)\n",
            "rules: @./AGENTS.md, then this\n",
        ] {
            assert_eq!(written(text, Some("x\n")).0, [AGENTS], "{text:?}");
        }
        for text in [
            "Write `@AGENTS.md` to import.\n",
            "```\n@AGENTS.md\n```\n",
            "me@AGENTS.md\n",
            "@AGENTS.md.bak\n",
        ] {
            assert_eq!(written(text, Some("x\n")).0, [CLAUDE, AGENTS], "{text:?}");
        }
    }
}
