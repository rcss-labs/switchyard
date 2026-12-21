//! What a repository carries that runs outside Switchyard's policy.
//!
//! Claude Code loads a repository's `.claude/settings*.json` hooks and `.mcp.json` servers.
//! Their commands are not seen by the PreToolUse hook and run outside the OS sandbox, so the
//! owner has to know before the first launch. Git LFS is reported too: no filter runs in a new
//! worktree, so large files arrive as pointer files.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::Path;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectScan {
    /// Hook events configured in the repository, such as `PreToolUse (.claude/settings.json)`.
    pub hooks: Vec<String>,
    /// MCP servers in `.mcp.json` and the project settings.
    pub mcp_servers: Vec<String>,
    pub uses_lfs: bool,
    /// The hook definitions themselves, canonically serialised: what the owner consents to. A
    /// change in any hook changes this text.
    pub hooks_detail: String,
}

const SETTINGS_FILES: [&str; 2] = [".claude/settings.json", ".claude/settings.local.json"];

fn read_json(path: &Path) -> Option<Value> {
    // A size cap: this file belongs to the repository, which the agent can write.
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > 1 << 20 {
        return None;
    }
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

pub fn scan(workspace: &Path) -> ProjectScan {
    let mut out = ProjectScan::default();
    let mut detail = std::collections::BTreeMap::new();
    for file in SETTINGS_FILES {
        let Some(settings) = read_json(&workspace.join(file)) else {
            continue;
        };
        if let Some(hooks) = settings.get("hooks").and_then(Value::as_object) {
            for (event, entries) in hooks {
                if entries.as_array().is_some_and(|a| !a.is_empty()) {
                    out.hooks.push(format!("{event} ({file})"));
                    detail.insert(format!("{file}:{event}"), entries.clone());
                }
            }
        }
        if let Some(servers) = settings.get("mcpServers").and_then(Value::as_object) {
            out.mcp_servers
                .extend(servers.keys().map(|k| format!("{k} ({file})")));
        }
    }
    if let Some(mcp) = read_json(&workspace.join(".mcp.json")) {
        if let Some(servers) = mcp.get("mcpServers").and_then(Value::as_object) {
            out.mcp_servers
                .extend(servers.keys().map(|k| format!("{k} (.mcp.json)")));
        }
    }
    out.hooks_detail = if detail.is_empty() {
        String::new()
    } else {
        serde_json::to_string(&detail).unwrap_or_default()
    };
    out.uses_lfs = std::fs::read_to_string(workspace.join(".gitattributes"))
        .map(|t| t.lines().any(|l| l.contains("filter=lfs")))
        .unwrap_or(false);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hooks_mcp_servers_and_lfs_are_found_and_empty_hook_lists_are_not() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir_all(root.join(".claude")).unwrap();
        std::fs::write(
            root.join(".claude/settings.json"),
            r#"{"hooks": {"Stop": [{"hooks": [{"type": "command", "command": "x"}]}], "PreToolUse": []}}"#,
        )
        .unwrap();
        std::fs::write(root.join(".mcp.json"), r#"{"mcpServers": {"db": {}}}"#).unwrap();
        std::fs::write(root.join(".gitattributes"), "*.bin filter=lfs diff=lfs\n").unwrap();
        let scan = scan(root);
        assert_eq!(scan.hooks, vec!["Stop (.claude/settings.json)"]);
        assert_eq!(scan.mcp_servers, vec!["db (.mcp.json)"]);
        assert!(scan.uses_lfs);
        assert_eq!(super::scan(&root.join("missing")), ProjectScan::default());
    }
}
