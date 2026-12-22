//! The conversations Codex keeps in a session's private `CODEX_HOME`.

use std::path::{Path, PathBuf};

pub fn collect_rollouts(dir: &Path, depth: u8, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() && depth < 3 {
            collect_rollouts(&path, depth + 1, out);
        } else if kind.is_file()
            && path
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("rollout-") && n.ends_with(".jsonl"))
        {
            out.push(path);
        }
    }
}

/// Does Codex have this conversation in the session's private directory? A resume names the file.
pub fn has_conversation(session_dir: &Path, conversation: &str) -> bool {
    let ending = format!("-{conversation}.jsonl");
    let mut files = Vec::new();
    collect_rollouts(&session_dir.join(".switchyard/sessions"), 0, &mut files);
    files.iter().any(|f| {
        f.file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.ends_with(&ending))
    })
}
