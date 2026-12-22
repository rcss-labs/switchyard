//! Reading skills and plugin folders for display. Never follows a symlink out of the
//! extension, never reads more than a fixed amount, and never fails on a broken entry.

use crate::util::is_valid_name;
use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

/// Largest SKILL.md or README shown.
pub const MAX_MARKDOWN_BYTES: u64 = 256 * 1024;
/// How much of a SKILL.md is read just to list it.
const HEADER_BYTES: u64 = 32 * 1024;
const MAX_DESCRIPTION_CHARS: usize = 500;
const MAX_FILES: usize = 2000;
const MAX_DEPTH: usize = 6;
const MAX_SETTINGS_BYTES: u64 = 1024 * 1024;

pub fn read_capped(path: &Path, cap: u64) -> std::io::Result<(String, bool)> {
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(cap + 1)
        .read_to_end(&mut bytes)?;
    let truncated = bytes.len() as u64 > cap;
    bytes.truncate(cap as usize);
    Ok((String::from_utf8_lossy(&bytes).into_owned(), truncated))
}

/// `root/rel` only if it is a real path that stays inside `root` after resolving symlinks.
pub fn contained(root: &Path, rel: &str) -> Option<PathBuf> {
    let root = root.canonicalize().ok()?;
    let resolved = root.join(rel).canonicalize().ok()?;
    resolved.starts_with(&root).then_some(resolved)
}

pub fn read_markdown(root: &Path, candidates: &[&str]) -> Option<String> {
    for rel in candidates {
        if let Some(path) = contained(root, rel) {
            if let Ok((mut text, truncated)) = read_capped(&path, MAX_MARKDOWN_BYTES) {
                if truncated {
                    text.push_str("\n\n[truncated]");
                }
                return Some(text);
            }
        }
    }
    None
}

#[derive(Debug, Default)]
pub struct Frontmatter {
    pub fields: HashMap<String, String>,
}

pub fn parse_frontmatter(text: &str) -> Frontmatter {
    let mut fields = HashMap::new();
    let mut lines = text.lines();
    if lines.next().map(str::trim) != Some("---") {
        return Frontmatter { fields };
    }
    let mut current: Option<(String, String)> = None;
    let flush = |cur: &mut Option<(String, String)>, fields: &mut HashMap<String, String>| {
        if let Some((k, v)) = cur.take() {
            fields.insert(k, v.trim().to_string());
        }
    };
    for line in lines {
        if line.trim() == "---" {
            break;
        }
        let indented = line.starts_with(' ') || line.starts_with('\t');
        if indented {
            if let Some((_, v)) = current.as_mut() {
                v.push(' ');
                v.push_str(line.trim());
            }
            continue;
        }
        flush(&mut current, &mut fields);
        if let Some((key, value)) = line.split_once(':') {
            let value = value.trim();
            let value = if matches!(value, ">" | "|" | ">-" | "|-" | ">+" | "|+") {
                ""
            } else {
                value.trim_matches(|c| c == '"' || c == '\'')
            };
            current = Some((key.trim().to_string(), value.to_string()));
        }
    }
    flush(&mut current, &mut fields);
    Frontmatter { fields }
}

#[derive(Debug)]
pub struct SkillEntry {
    /// Folder name; the only part that is ever joined to a path.
    pub dir_name: String,
    pub path: PathBuf,
    pub canonical: Option<PathBuf>,
    pub name: String,
    pub description: String,
    pub version: Option<String>,
    pub runs_code: Vec<String>,
    /// Found below a container folder (such as `synced`), which something else manages.
    pub nested: bool,
}

fn cap_chars(text: &str) -> String {
    text.chars().take(MAX_DESCRIPTION_CHARS).collect()
}

/// One entry of a skills folder. `None` when it is not a skill folder at all.
pub fn read_skill(entry: &Path, dir_name: &str) -> Option<SkillEntry> {
    let is_link = fs::symlink_metadata(entry).ok()?.file_type().is_symlink();
    let mut skill = SkillEntry {
        dir_name: dir_name.to_string(),
        path: entry.to_path_buf(),
        canonical: None,
        name: dir_name.to_string(),
        description: String::new(),
        version: None,
        runs_code: vec![],
        nested: false,
    };
    match fs::metadata(entry) {
        Err(_) => {
            skill.description = if is_link {
                "[broken symlink: its target is missing]".into()
            } else {
                "[folder could not be read]".into()
            };
            return Some(skill);
        }
        Ok(meta) if !meta.is_dir() => return None,
        Ok(_) => {}
    }
    skill.canonical = entry.canonicalize().ok();
    let md = fs::symlink_metadata(entry.join("SKILL.md")).ok();
    if md.is_none() {
        skill.description = "[SKILL.md is missing]".into();
        return Some(skill);
    }
    let Some(path) = contained(entry, "SKILL.md") else {
        skill.description = "[SKILL.md is unreadable or points outside the skill folder]".into();
        return Some(skill);
    };
    match read_capped(&path, HEADER_BYTES) {
        Err(_) => skill.description = "[SKILL.md could not be read]".into(),
        Ok((text, _)) => {
            let fm = parse_frontmatter(&text).fields;
            if let Some(name) = fm.get("name").filter(|n| !n.is_empty()) {
                skill.name = cap_chars(name);
            }
            skill.description = match fm.get("description") {
                Some(d) if !d.is_empty() => cap_chars(d),
                _ => "[SKILL.md has no description]".into(),
            };
            skill.version = fm.get("version").filter(|v| !v.is_empty()).cloned();
            if fm.contains_key("hooks") {
                skill.runs_code.push("hooks".into());
            }
        }
    }
    Some(skill)
}

/// How far below a container folder skills are looked for: `container/org/skill`.
const CONTAINER_DEPTH: usize = 2;
const MAX_NESTED: usize = 500;

/// Skill folders below a folder that is not a skill itself. Symlinks are never followed.
fn nested_skills(dir: &Path, depth: usize, out: &mut Vec<SkillEntry>) {
    let Ok(read) = fs::read_dir(dir) else {
        return;
    };
    let mut names: Vec<String> = read
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| is_valid_name(n))
        .collect();
    names.sort();
    for name in names {
        if out.len() >= MAX_NESTED {
            return;
        }
        let path = dir.join(&name);
        if fs::symlink_metadata(path.join("SKILL.md")).is_ok() {
            if let Some(mut skill) = read_skill(&path, &name) {
                skill.nested = true;
                out.push(skill);
            }
        } else if depth < CONTAINER_DEPTH {
            nested_skills(&path, depth + 1, out);
        }
    }
}

/// All skills directly under a skills folder; dot-folders and unusable names are skipped.
/// A folder without a `SKILL.md` that holds skills below it is a container: those skills are
/// listed instead of the folder. An empty one stays listed, as broken.
pub fn scan_skills_dir(root: &Path) -> Vec<SkillEntry> {
    let Ok(read) = fs::read_dir(root) else {
        return vec![];
    };
    let mut names: Vec<String> = read
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| is_valid_name(n))
        .collect();
    names.sort();
    let mut out = vec![];
    for name in names {
        let path = root.join(&name);
        let is_real_dir = fs::symlink_metadata(&path).is_ok_and(|m| m.is_dir());
        if is_real_dir && fs::symlink_metadata(path.join("SKILL.md")).is_err() {
            let mut inside = vec![];
            nested_skills(&path, 1, &mut inside);
            if !inside.is_empty() {
                out.extend(inside);
                continue;
            }
        }
        out.extend(read_skill(&path, &name));
    }
    out
}

/// Files below `root`, relative with '/' separators. Symlinks are skipped entirely.
pub fn list_files(root: &Path) -> Vec<String> {
    let Ok(root) = root.canonicalize() else {
        return vec![];
    };
    let mut out = BTreeSet::new();
    let mut stack = vec![(root.clone(), 0usize)];
    while let Some((dir, depth)) = stack.pop() {
        let Ok(read) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in read.flatten() {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if kind.is_symlink() || name == ".git" || name == "node_modules" {
                continue;
            }
            if kind.is_dir() && depth < MAX_DEPTH {
                stack.push((entry.path(), depth + 1));
            } else if kind.is_file() {
                if let Ok(rel) = entry.path().strip_prefix(&root) {
                    out.insert(rel.to_string_lossy().replace('\\', "/"));
                }
            }
            if out.len() >= MAX_FILES {
                return out.into_iter().collect();
            }
        }
    }
    out.into_iter().collect()
}

fn json_file(root: &Path, rel: &str) -> Option<serde_json::Value> {
    let path = contained(root, rel)?;
    let (text, _) = read_capped(&path, MAX_MARKDOWN_BYTES).ok()?;
    serde_json::from_str(&text).ok()
}

fn exists(root: &Path, rel: &str) -> bool {
    fs::symlink_metadata(root.join(rel)).is_ok()
}

const ORDER: [&str; 5] = ["hooks", "mcp_servers", "lsp_servers", "executables", "apps"];

/// Parts of a plugin folder that run code outside the agent's sandbox.
pub fn scan_runs_code(dir: &Path) -> Vec<String> {
    let mut found = BTreeSet::new();
    for manifest in [".claude-plugin/plugin.json", ".codex-plugin/plugin.json"] {
        if let Some(m) = json_file(dir, manifest) {
            for (key, label) in [
                ("hooks", "hooks"),
                ("mcpServers", "mcp_servers"),
                ("lspServers", "lsp_servers"),
                ("apps", "apps"),
            ] {
                if m.get(key).is_some_and(|v| !v.is_null()) {
                    found.insert(label);
                }
            }
        }
    }
    for (rel, label) in [
        ("hooks/hooks.json", "hooks"),
        (".mcp.json", "mcp_servers"),
        (".lsp.json", "lsp_servers"),
        (".app.json", "apps"),
    ] {
        if exists(dir, rel) {
            found.insert(label);
        }
    }
    if fs::read_dir(dir.join("bin")).is_ok_and(|mut r| r.next().is_some()) {
        found.insert("executables");
    }
    ORDER
        .iter()
        .filter(|l| found.contains(*l))
        .map(|l| l.to_string())
        .collect()
}

pub fn merge_flags(parts: &[&[String]]) -> Vec<String> {
    let all: BTreeSet<&str> = parts
        .iter()
        .flat_map(|p| p.iter().map(String::as_str))
        .collect();
    let mut out: Vec<String> = ORDER
        .iter()
        .filter(|l| all.contains(*l))
        .map(|l| l.to_string())
        .collect();
    out.extend(
        all.iter()
            .filter(|l| !ORDER.contains(l))
            .map(|l| l.to_string()),
    );
    out
}

/// Description from a plugin manifest.
pub fn plugin_description(dir: &Path) -> Option<String> {
    for manifest in [".claude-plugin/plugin.json", ".codex-plugin/plugin.json"] {
        if let Some(m) = json_file(dir, manifest) {
            let text = m.get("description").and_then(|v| v.as_str()).or_else(|| {
                m.pointer("/interface/shortDescription")
                    .and_then(|v| v.as_str())
            });
            if let Some(t) = text.filter(|t| !t.is_empty()) {
                return Some(cap_chars(t));
            }
        }
    }
    None
}

/// `skillOverrides` entries from Claude Code settings files that set a skill to "off".
pub fn skills_switched_off(settings_dirs: &[PathBuf]) -> BTreeSet<String> {
    let mut off = BTreeSet::new();
    for dir in settings_dirs {
        for file in ["settings.json", "settings.local.json"] {
            let Ok((text, _)) = read_capped(&dir.join(file), MAX_SETTINGS_BYTES) else {
                continue;
            };
            let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else {
                continue;
            };
            if let Some(map) = value.get("skillOverrides").and_then(|v| v.as_object()) {
                for (name, state) in map {
                    if state.as_str() == Some("off") {
                        off.insert(name.clone());
                    } else {
                        off.remove(name);
                    }
                }
            }
        }
    }
    off
}

/// Folders that hold a plugin's skills: `skills/` and what the manifests' `skills` key names
/// (a path or a list of paths, relative to the plugin). Paths that leave the plugin are skipped.
pub fn plugin_skill_roots(dir: &Path) -> Vec<PathBuf> {
    let mut roots = vec![dir.join("skills")];
    for manifest in [".claude-plugin/plugin.json", ".codex-plugin/plugin.json"] {
        let Some(m) = json_file(dir, manifest) else {
            continue;
        };
        let named: Vec<&str> = match m.get("skills") {
            Some(serde_json::Value::String(s)) => vec![s.as_str()],
            Some(serde_json::Value::Array(a)) => a.iter().filter_map(|v| v.as_str()).collect(),
            _ => vec![],
        };
        for rel in named {
            let rel = rel.trim_start_matches("./").trim_end_matches('/');
            let plain = Path::new(rel)
                .components()
                .all(|c| matches!(c, std::path::Component::Normal(_)));
            if rel.is_empty() || !plain || contained(dir, rel).is_none() {
                continue;
            }
            let root = dir.join(rel);
            if !roots.contains(&root) {
                roots.push(root);
            }
        }
    }
    roots
}

/// Version from a plugin manifest.
pub fn plugin_version(dir: &Path) -> Option<String> {
    [".claude-plugin/plugin.json", ".codex-plugin/plugin.json"]
        .iter()
        .filter_map(|m| json_file(dir, m))
        .find_map(|m| m.get("version").and_then(|v| v.as_str()).map(cap_chars))
        .filter(|v| !v.is_empty() && v != "unknown")
}
