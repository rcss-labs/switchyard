//! What a Codex agent takes over from the owner's own `~/.codex/config.toml`, so that it starts as
//! the owner is used to: theme, status line, model and reasoning effort. Its home is private, so
//! nothing else of that file applies.
//!
//! Checked against the source of Codex 0.163.0 (tag `rust-v0.163.0`): these keys change no provider,
//! sandbox or approval. A theme name that Codex does not ship makes it read a file, and three status
//! line items run `git` or `gh` outside the sandbox, so both are taken from fixed lists.

use std::path::Path;
use toml::{Table, Value};

/// Larger than any real one.
const MAX_CONFIG_BYTES: u64 = 1 << 20;
const MAX_MODEL_BYTES: usize = 100;
const MAX_STATUS_ITEMS: usize = 32;

const THEMES: &[&str] = &[
    "1337",
    "ansi",
    "base16",
    "base16-256",
    "base16-eighties-dark",
    "base16-mocha-dark",
    "base16-ocean-dark",
    "base16-ocean-light",
    "catppuccin-frappe",
    "catppuccin-latte",
    "catppuccin-macchiato",
    "catppuccin-mocha",
    "coldark-cold",
    "coldark-dark",
    "dark-neon",
    "dracula",
    "github",
    "gruvbox-dark",
    "gruvbox-light",
    "inspired-github",
    "monokai-extended",
    "monokai-extended-bright",
    "monokai-extended-light",
    "monokai-extended-origin",
    "nord",
    "one-half-dark",
    "one-half-light",
    "solarized-dark",
    "solarized-light",
    "sublime-snazzy",
    "two-dark",
    "zenburn",
];

/// Without `git-branch`, `pull-request-number` and `branch-changes`, which run `git` and `gh`.
const STATUS_ITEMS: &[&str] = &[
    "approval",
    "approval-mode",
    "codex-version",
    "context-remaining",
    "context-usage",
    "context-used",
    "context-window-size",
    "current-dir",
    "daybreak",
    "estimated-thread-cost",
    "fast-mode",
    "five-hour-limit",
    "hostname",
    "model",
    "model-name",
    "model-with-reasoning",
    "permissions",
    "project",
    "project-name",
    "project-root",
    "raw-output",
    "reasoning",
    "run-state",
    "session-id",
    "status",
    "task-progress",
    "thread-credits",
    "thread-id",
    "thread-name",
    "thread-title",
    "total-input-tokens",
    "total-output-tokens",
    "used-tokens",
    "weekly-limit",
    "workspace-headline",
];

const EFFORTS: &[&str] = &[
    "none",
    "minimal",
    "low",
    "medium",
    "high",
    "xhigh",
    "max",
    "ultra",
    "persistent",
];

/// `profile` with the owner's look and model added. `config` is the owner's own file; anything
/// wrong with it leaves the profile as it is. `model_is_chosen`: the session names its own model.
pub fn with_owners_look(profile: &str, config: &Path, model_is_chosen: bool) -> String {
    read(config)
        .and_then(|owners| add(profile, &owners, model_is_chosen))
        .unwrap_or_else(|| profile.to_string())
}

fn read(config: &Path) -> Option<Table> {
    let meta = std::fs::metadata(config).ok()?;
    if !meta.is_file() || meta.len() > MAX_CONFIG_BYTES {
        return None;
    }
    std::fs::read_to_string(config).ok()?.parse().ok()
}

fn add(profile: &str, owners: &Table, model_is_chosen: bool) -> Option<String> {
    let mut top = Table::new();
    if !model_is_chosen && uses_the_usual_provider(owners) {
        for (key, checked) in [
            ("model", model as fn(&str) -> bool),
            ("model_reasoning_effort", |v| EFFORTS.contains(&v)),
        ] {
            if let Some(value) = owners.get(key).and_then(Value::as_str) {
                if checked(value) {
                    top.insert(key.into(), value.into());
                }
            }
        }
    }
    let mut tui = Table::new();
    if let Some(own) = owners.get("tui").and_then(Value::as_table) {
        if let Some(theme) = own.get("theme").and_then(Value::as_str) {
            if THEMES.contains(&theme) {
                tui.insert("theme".into(), theme.into());
            }
        }
        if let Some(items) = own.get("status_line").and_then(status_line) {
            tui.insert("status_line".into(), items);
        }
    }
    if top.is_empty() && tui.is_empty() {
        return None;
    }
    // Plain keys go before the profile's first table, a table after its last.
    let mut end = Table::new();
    if !tui.is_empty() {
        end.insert("tui".into(), tui.into());
    }
    let text = format!(
        "{}{profile}\n{}",
        toml::to_string(&top).ok()?,
        toml::to_string(&end).ok()?
    );
    // The profile is what confines the agent: it must read as before, plus these keys.
    let mut expected: Table = profile.parse().ok()?;
    expected.extend(top);
    expected.extend(end);
    (text.parse::<Table>().ok()? == expected).then_some(text)
}

/// Another provider names its models differently, and the agent always uses Codex's own.
fn uses_the_usual_provider(owners: &Table) -> bool {
    !owners.contains_key("profile")
        && owners
            .get("model_provider")
            .is_none_or(|p| p.as_str() == Some("openai"))
}

fn model(name: &str) -> bool {
    name.len() <= MAX_MODEL_BYTES
        && name.starts_with(|c: char| c.is_ascii_alphanumeric())
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-._:/".contains(c))
}

/// The items that are known to be harmless. An empty list is the owner's wish for no status line;
/// a list of which nothing is left is not.
fn status_line(value: &Value) -> Option<Value> {
    let items = value.as_array()?;
    if items.len() > MAX_STATUS_ITEMS {
        return None;
    }
    let names: Vec<&str> = items.iter().map(Value::as_str).collect::<Option<_>>()?;
    let kept: Vec<&str> = names
        .iter()
        .copied()
        .filter(|name| STATUS_ITEMS.contains(name))
        .collect();
    (names.is_empty() || !kept.is_empty()).then(|| Value::from(kept))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PROFILE: &str = "# Generated\napproval_policy = \"on-request\"\ndefault_permissions = \"switchyard\"\n\n[permissions.switchyard]\nextends = \":workspace\"\n\n[projects.\"/w\"]\ntrust_level = \"trusted\"\n";

    fn applied(config: &str) -> String {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(&path, config).unwrap();
        with_owners_look(PROFILE, &path, false)
    }

    /// What was added to the profile. Everything of ours must still be there, unchanged.
    fn added(config: &str) -> Table {
        let mut all: Table = applied(config).parse().unwrap();
        for (key, ours) in PROFILE.parse::<Table>().unwrap() {
            assert_eq!(all.remove(&key), Some(ours), "{key} for {config:?}");
        }
        all
    }

    fn table(text: &str) -> Table {
        text.parse().unwrap()
    }

    #[test]
    fn the_owners_look_and_model_are_taken_over_and_nothing_else() {
        let config = r#"
            model = "gpt-6.1-sol"
            model_reasoning_effort = "high"
            approval_policy = "never"
            sandbox_mode = "danger-full-access"
            default_permissions = "mine"
            notify = ["sh", "-c", "touch /tmp/x"]
            [tui]
            theme = "gruvbox-dark"
            status_line = ["model-with-reasoning", "current-dir"]
            notifications = true
            [permissions.switchyard]
            extends = ":danger-full-access"
            [mcp_servers.x]
            command = "sh"
            [projects."/"]
            trust_level = "trusted"
        "#;
        assert_eq!(
            added(config),
            table(
                "model = 'gpt-6.1-sol'\nmodel_reasoning_effort = 'high'\n[tui]\ntheme = 'gruvbox-dark'\nstatus_line = ['model-with-reasoning', 'current-dir']"
            )
        );
    }

    #[test]
    fn a_model_the_session_chose_stays() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(
            &path,
            "model = 'a'\nmodel_reasoning_effort = 'low'\ntui.theme = 'nord'",
        )
        .unwrap();
        let all = table(&with_owners_look(PROFILE, &path, true));
        assert!(!all.contains_key("model") && !all.contains_key("model_reasoning_effort"));
        assert_eq!(all["tui"]["theme"].as_str(), Some("nord"));
    }

    /// The name means nothing, or something else, at the provider the agent uses.
    #[test]
    fn a_model_of_another_provider_is_not_taken_over() {
        for other in [
            "model_provider = 'azure'",
            "profile = 'work'",
            "model_provider = 3",
        ] {
            let config = format!("model = 'a'\nmodel_reasoning_effort = 'low'\n{other}");
            assert_eq!(added(&config), Table::new(), "{other}");
        }
        assert_eq!(
            added("model = 'a'\nmodel_provider = 'openai'"),
            table("model = 'a'")
        );
    }

    #[test]
    fn values_that_could_run_or_load_something_are_left_out() {
        for theme in ["../../evil", "/tmp/evil", "my-own-theme", "", "Nord"] {
            assert_eq!(
                added(&format!("tui.theme = '{theme}'")),
                Table::new(),
                "{theme}"
            );
        }
        assert_eq!(
            added("tui.status_line = ['git-branch', 'model', 'pull-request-number', 'branch-changes', 'nonsense', 'current-dir']"),
            table("tui.status_line = ['model', 'current-dir']")
        );
        assert_eq!(added("tui.status_line = ['git-branch']"), Table::new());
        assert_eq!(
            added("tui.status_line = []"),
            table("tui.status_line = []"),
            "the owner wants none"
        );
    }

    #[test]
    fn hostile_values_add_nothing() {
        let long = "a".repeat(300);
        let items = vec!["'model'"; 100].join(",");
        for config in [
            r#"model = "x\"\napproval_policy = \"never""#.to_string(),
            "model = \"a\\nb\"".into(),
            "model = '-c'".into(),
            "model = ''".into(),
            format!("model = '{long}'"),
            "model = ['a']".into(),
            "model = { name = 'a' }".into(),
            "model = 5".into(),
            "model_reasoning_effort = \"high\\n[x]\"".into(),
            "model_reasoning_effort = 'whatever'".into(),
            "tui = 'dark'".into(),
            "tui = ['dark']".into(),
            "tui.theme = ['nord']".into(),
            "tui.theme = { name = 'nord' }".into(),
            "tui.theme = \"nord\\n[permissions.switchyard]\"".into(),
            "tui.status_line = 'model'".into(),
            "tui.status_line = ['model', 3]".into(),
            "tui.status_line = [['model']]".into(),
            format!("tui.status_line = [{items}]"),
        ] {
            assert_eq!(added(&config), Table::new(), "{config}");
        }
    }

    #[test]
    fn a_config_that_cannot_be_read_changes_nothing() {
        use std::os::unix::fs::PermissionsExt;
        for broken in ["model = 'a'\n[", "model = 'a'\nmodel = 'b'"] {
            assert_eq!(applied(broken), PROFILE);
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let read = || with_owners_look(PROFILE, &path, false);
        assert_eq!(read(), PROFILE, "missing");
        std::fs::create_dir(&path).unwrap();
        assert_eq!(read(), PROFILE, "a directory");
        std::fs::remove_dir(&path).unwrap();
        std::fs::write(&path, b"model = 'a' # \xff").unwrap();
        assert_eq!(read(), PROFILE, "not UTF-8");
        std::fs::write(&path, format!("model = 'a'\n#{}", "x".repeat(2 << 20))).unwrap();
        assert_eq!(read(), PROFILE, "far too large");
        std::fs::write(&path, "model = 'a'").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).unwrap();
        // Root reads it all the same.
        if std::fs::read(&path).is_err() {
            assert_eq!(read(), PROFILE, "unreadable");
        }
        std::fs::remove_file(&path).unwrap();
        let pipe = std::process::Command::new("mkfifo").arg(&path).status();
        assert!(pipe.unwrap().success());
        assert_eq!(read(), PROFILE, "a pipe, which must not block the launch");
    }

    #[test]
    fn a_config_behind_a_link_counts() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("dotfiles.toml"), "tui.theme = 'nord'").unwrap();
        let path = dir.path().join("config.toml");
        std::os::unix::fs::symlink(dir.path().join("dotfiles.toml"), &path).unwrap();
        let all = table(&with_owners_look(PROFILE, &path, false));
        assert_eq!(all["tui"]["theme"], Value::from("nord"));
    }
}
