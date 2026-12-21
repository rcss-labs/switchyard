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
    /// Codex: files that run or configure things once the folder is trusted (`.codex/config.toml`,
    /// `.codex/hooks.json`, rules).
    pub codex_project: Vec<String>,
    /// The same for Codex, as the exact text the owner consents to (large files by SHA-256).
    pub codex_detail: String,
}

impl ProjectScan {
    /// What runs outside the policy for this agent, and the exact text of it.
    pub fn gated(&self, claude: bool) -> (&[String], &str) {
        if claude {
            (&self.hooks, &self.hooks_detail)
        } else {
            (&self.codex_project, &self.codex_detail)
        }
    }
}

const CODEX_FILES: [&str; 2] = [".codex/config.toml", ".codex/hooks.json"];
const CODEX_RULES_DIR: &str = ".codex/rules";
const MAX_CODEX_FILE: u64 = 64 * 1024;

/// A repository file as consent text: its content, or its hash when large.
fn consent_text(path: &Path) -> Option<String> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    if meta.file_type().is_symlink() {
        return Some("(symbolic link)".into());
    }
    if !meta.is_file() {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    Some(if meta.len() <= MAX_CODEX_FILE {
        String::from_utf8_lossy(&bytes).into_owned()
    } else {
        format!("sha256:{}", switchyard_proto::linkkey::sha256_hex(&bytes))
    })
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
    let mut codex = std::collections::BTreeMap::new();
    for file in CODEX_FILES {
        if let Some(text) = consent_text(&workspace.join(file)) {
            codex.insert(file.to_string(), text);
        }
    }
    if let Ok(entries) = std::fs::read_dir(workspace.join(CODEX_RULES_DIR)) {
        for entry in entries.flatten().take(200) {
            let name = format!("{CODEX_RULES_DIR}/{}", entry.file_name().to_string_lossy());
            if let Some(text) = consent_text(&entry.path()) {
                codex.insert(name, text);
            }
        }
    }
    out.codex_project = codex.keys().cloned().collect();
    out.codex_detail = if codex.is_empty() {
        String::new()
    } else {
        serde_json::to_string(&codex).unwrap_or_default()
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

    #[test]
    fn codex_project_config_hooks_and_rules_are_found_with_their_text() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        assert!(scan(root).codex_project.is_empty());
        std::fs::create_dir_all(root.join(".codex/rules")).unwrap();
        std::fs::write(root.join(".codex/config.toml"), "model = \"x\"\n").unwrap();
        std::fs::write(root.join(".codex/rules/default.rules"), "prefix_rule()").unwrap();
        let first = scan(root);
        assert_eq!(
            first.codex_project,
            vec![".codex/config.toml", ".codex/rules/default.rules"]
        );
        assert!(first.codex_detail.contains("model = "));
        // Claude's list is unaffected, and a change in the text changes what is consented to.
        assert!(first.hooks.is_empty());
        std::fs::write(root.join(".codex/config.toml"), "model = \"y\"\n").unwrap();
        assert_ne!(scan(root).codex_detail, first.codex_detail);
    }
}
